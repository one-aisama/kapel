//! Stand-in claude program: plays the script stored next to this executable.

use std::io::Write;
use std::time::Duration;

/// Ends the process after the limit, so that a hung stand-in fails its test.
fn start_limit() {
    let limit = std::env::var("KAPEL_STANDIN_LIMIT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(Duration::from_secs(120), Duration::from_millis);
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        let _ = writeln!(std::io::stderr(), "stand-in time limit of {limit:?} reached");
        std::process::exit(124);
    });
}

fn main() {
    start_limit();
    let script_path = std::env::current_exe().map(|p| p.with_extension("script"));
    let script = match script_path {
        Ok(p) => std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) => Err(e.to_string()),
    };
    let result = script.and_then(|s| {
        let call = kapel::standin::Call {
            exe: std::env::current_exe().map_err(|e| e.to_string())?,
            args: std::env::args().skip(1).collect(),
            cwd: std::env::current_dir().map_err(|e| e.to_string())?,
        };
        let mut input = std::io::stdin().lock();
        kapel::standin::run(&s, &call, &mut input, &mut std::io::stdout(), &mut std::io::stderr())
    });
    match result {
        Ok(code) => std::process::exit(code),
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(2);
        }
    }
}
