//! Stand-in for claude in tests: prints an init line (session_id is its own pid), then echoes each input line.

// Modes (the first argument):
// "ctl": after the first input line, ask can_use_tool (q1). "hook": like "ctl", then also hook_callback (q2) of
// PreToolUse. "hook-post": like "hook", but the callback is of PostToolUse.
// "closed": read the first input line, close own input, ask can_use_tool (q1), stay alive.
// "args": after init, print a line with the own arguments (checks --resume).
// "wrap": echo each input line inside {"type":"echo","line":<line>} (parsed as Other, so the whole line is compared).
// "noise": a non-JSON line, an empty line, a valid line, stderr lines (one not UTF-8, then a good one), then bytes
// that are not UTF-8. "exit": exit right after init. "hang": after input closes, stay alive (same pid).
// "caps" <json>: init carries these capabilities, then stay alive.
// "pid-ask" <file>: write the own pid to the file, init, ask can_use_tool (q1), stay alive.
// "pid-bad" <file>: write the own pid to the file, no init, print a line that is not UTF-8, stay alive.
// "err-first": 200 short stderr lines (more than the channel of Process holds), only then init, then stay alive.
// "cwd": no init, print {"type":"echo","cwd":<working folder>} and exit.
// "serve": no init; read a line, send mcp_message (q3), read a line, print {"type":"echo","got":<line>}.
// "Stay alive" lasts 60 s at most. Every mode, also one that reads its input, ends after 120 s with code 124.

use filedescriptor::{FileDescriptor, Pipe, StdioDescriptor};
use std::io::{self, BufRead, Write};
use std::time::Duration;

const CAN_USE_TOOL: &str = r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#;
const MCP_MESSAGE: &str = r#"{"type":"control_request","request_id":"q3","request":{"subtype":"mcp_message","server_name":"kapel","message":{"id":0}}}"#;
const HOOK_CALLBACK: &str = r#"{"type":"control_request","request_id":"q2","request":{"subtype":"hook_callback","callback_id":"hook_0","input":{"hook_event_name":"PreToolUse","tool_name":"Bash"}}}"#;

/// Write the bytes and a newline, then flush: the parent waits for every line.
fn emit(mut to: impl Write, line: &[u8]) -> io::Result<()> {
    to.write_all(line)?;
    to.write_all(b"\n")?;
    to.flush()
}

/// Stay alive without reading or writing, bounded so that no process is left behind.
fn stay_alive() -> io::Result<()> {
    std::thread::sleep(Duration::from_secs(60));
    Ok(())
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
    // Detached on purpose: a hung child must fail its test, never hang the whole check.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(120));
        // The process ends either way, so a failed write changes nothing.
        let _ = emit(io::stderr(), b"fake_claude: time limit reached");
        std::process::exit(124);
    });
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map_or("", String::as_str);
    let out = |line: &[u8]| emit(io::stdout().lock(), line);
    let pid = std::process::id();
    let value = args.get(1).map_or("", String::as_str);
    if mode == "pid-ask" || mode == "pid-bad" {
        std::fs::write(value, pid.to_string())?;
    }
    if mode == "pid-bad" {
        out(b"\xff")?;
        return stay_alive();
    }
    if mode == "cwd" {
        let cwd = std::env::current_dir()?;
        let line = serde_json::json!({"type":"echo","cwd":cwd.to_string_lossy()});
        return out(line.to_string().as_bytes());
    }
    if mode == "serve" {
        let mut input = io::stdin().lock();
        input.read_until(b'\n', &mut Vec::new())?;
        out(MCP_MESSAGE.as_bytes())?;
        let mut got = Vec::new();
        if input.read_until(b'\n', &mut got)? > 0 && got.pop() == Some(b'\n') {
            out(&[br#"{"type":"echo","got":"#, got.as_slice(), b"}"].concat())?;
        }
        return Ok(());
    }
    if mode == "err-first" {
        for i in 0..200 {
            emit(io::stderr().lock(), format!("err {i}").as_bytes())?;
        }
    }
    let caps = if mode == "caps" { value } else { "[]" };
    let init =
        format!(r#"{{"type":"system","subtype":"init","session_id":"{pid}","model":"fake","capabilities":{caps}}}"#);
    out(init.as_bytes())?;
    match mode {
        "noise" => {
            out(b"not json")?;
            out(b"")?;
            out(br#"{"type":"system","subtype":"after"}"#)?;
            for line in [&b"boom"[..], b"\xff", b"after-bad"] {
                emit(io::stderr().lock(), line)?;
            }
            return out(b"\xff");
        }
        "exit" => return Ok(()),
        "closed" => {
            io::stdin().lock().read_until(b'\n', &mut Vec::new())?;
            close_input()?;
            out(CAN_USE_TOOL.as_bytes())?;
            return stay_alive();
        }
        "caps" | "err-first" => return stay_alive(),
        "pid-ask" => {
            out(CAN_USE_TOOL.as_bytes())?;
            return stay_alive();
        }
        "args" => {
            let joined = args.join(" ");
            let line = format!(r#"{{"type":"system","subtype":"args","args":"{joined}"}}"#);
            out(line.as_bytes())?;
        }
        _ => {}
    }
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    let mut sent = false;
    // A last line without a newline is not echoed.
    while input.read_until(b'\n', &mut line)? > 0 && line.pop() == Some(b'\n') {
        if mode == "wrap" {
            out(&[br#"{"type":"echo","line":"#, line.as_slice(), b"}"].concat())?;
        } else {
            out(&line)?;
        }
        if !sent && (mode == "ctl" || mode == "hook" || mode == "hook-post") {
            sent = true;
            out(CAN_USE_TOOL.as_bytes())?;
            if mode == "hook" {
                out(HOOK_CALLBACK.as_bytes())?;
            }
            if mode == "hook-post" {
                out(HOOK_CALLBACK.replace("PreToolUse", "PostToolUse").as_bytes())?;
            }
        }
        line.clear();
    }
    if mode == "hang" {
        stay_alive()?;
    }
    Ok(())
}
