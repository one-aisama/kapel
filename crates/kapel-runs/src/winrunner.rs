//! The runner of one Windows gate step inside the gate user: its request, its run and its result (R-077, R-133, R-053).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The result text of a step that passed its time limit.
const TIMED_OUT: &str = "timed out\n";

/// What the runner is asked to do for one step: the JSON of the request file in the run folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The whole command line, quoted by the usual Windows rules.
    pub command_line: String,
    /// The whole environment of the step, pairs of name and value.
    pub environment: Vec<(String, String)>,
    /// The working folder.
    pub folder: PathBuf,
    /// The desktop of the step.
    pub desktop: String,
    /// The synthetic SID of the run.
    pub run_sid: String,
    /// The time limit of the step, in seconds.
    pub limit_secs: u64,
    /// The new file that takes both outputs of the step.
    pub output: PathBuf,
    /// The file that takes the result; it lies in the folder `result` of the run folder, which the step cannot write.
    pub result: PathBuf,
}

/// Runs the step of the request file at `path` and writes its exit code, or that it timed out, to the result file.
/// Any failure is an error and leaves no result file. Only Windows runs a step.
pub fn run_request(path: &Path) -> io::Result<()> {
    let request: Request = serde_json::from_slice(&std::fs::read(path)?)?;
    // An earlier result or marker must not pass for one of this run.
    for left in [&request.result, &started_path(&request.result)] {
        match std::fs::remove_file(left) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    let code = run(&request)?;
    // A write that failed half way must not leave a file behind; its own error is the one to report.
    std::fs::write(&request.result, result_text(code)).inspect_err(|_| drop(std::fs::remove_file(&request.result)))
}

/// The marker next to the result file at `result` that tells the step was started.
pub(crate) fn started_path(result: &Path) -> PathBuf {
    result.with_extension("started")
}

/// The exit code in the result file at `path`. A missing file, a partial or other text and a time out are no result.
pub fn read_result(path: &Path) -> Option<i32> {
    code_of(&std::fs::read_to_string(path).ok()?)
}

/// The text of a result; `None` is a time out. The closing line end tells a whole code from a partial one.
fn result_text(code: Option<i32>) -> String {
    code.map_or_else(|| TIMED_OUT.to_string(), |code| format!("{code}\n"))
}

fn code_of(text: &str) -> Option<i32> {
    let code = text.strip_suffix('\n')?.parse().ok()?;
    (result_text(Some(code)) == text).then_some(code)
}

/// Starts the step under a write-restricted token in its own job and waits; `None` is a time out.
#[cfg(windows)]
fn run(request: &Request) -> io::Result<Option<i32>> {
    use kapel_winsandbox::attrs::StdHandles;
    use kapel_winsandbox::job::Job;
    use kapel_winsandbox::sid::Sid;
    use kapel_winsandbox::spawn::{Outcome, Start, spawn};
    use kapel_winsandbox::token::Token;

    let run = Sid::from_text(&request.run_sid)?;
    let logon = Sid::current_logon()?;
    let everyone = Sid::from_text("S-1-1-0")?;
    let system = Sid::from_text("S-1-5-18")?;
    let user = Sid::current_user()?;
    let token = Token::write_restricted(&[&run, &logon, &everyone], &[&logon, &run, &system, &user])?;
    let job = Job::kill_on_close()?;
    let std = StdHandles::new(&request.output)?;
    let pairs = request.environment.iter();
    let environment: Vec<(&str, &str)> = pairs.map(|(name, value)| (name.as_str(), value.as_str())).collect();
    let start = Start {
        command_line: &request.command_line,
        environment: &environment,
        folder: &request.folder,
        desktop: Some(&request.desktop),
    };
    let limit = std::time::Duration::from_secs(request.limit_secs);
    let child = spawn(&token, &job, &std, &start)?;
    std::fs::write(started_path(&request.result), "")?;
    match child.wait(limit)? {
        Outcome::Exited(code) => Ok(Some(code.cast_signed())),
        Outcome::TimedOut => Ok(None),
    }
}

#[cfg(not(windows))]
fn run(_request: &Request) -> io::Result<Option<i32>> {
    let message = "a Windows gate step runs on Windows only";
    Err(io::Error::new(io::ErrorKind::Unsupported, message))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new folder of one test with a request file for `command_line`.
    fn prepared(name: &str, command_line: &str) -> io::Result<(PathBuf, Request)> {
        let folder = std::env::temp_dir().join(format!("kapel-winrunner-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder)?;
        let request = Request {
            command_line: command_line.to_string(),
            environment: vec![("SystemRoot".to_string(), r"C:\Windows".to_string())],
            folder: folder.clone(),
            desktop: "desktop".to_string(),
            run_sid: "S-1-5-21-1111-2222-3333-4444".to_string(),
            limit_secs: 60,
            output: folder.join("output"),
            result: folder.join("result"),
        };
        Ok((folder, request))
    }

    fn written(folder: &Path, request: &Request) -> io::Result<PathBuf> {
        let path = folder.join("request.json");
        std::fs::write(&path, serde_json::to_vec(request)?)?;
        Ok(path)
    }

    #[test]
    fn a_request_round_trips_and_other_texts_are_refused() -> io::Result<()> {
        let (folder, request) = prepared("text", "tool a")?;
        let text = serde_json::to_string(&request)?;
        assert_eq!(serde_json::from_str::<Request>(&text)?, request);
        let more = text.replacen('{', r#"{"more":1,"#, 1);
        for bad in [more.as_str(), &text[..text.len() - 1], "{}"] {
            assert!(serde_json::from_str::<Request>(bad).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(folder)
    }

    #[test]
    fn only_a_whole_exit_code_is_a_result() -> io::Result<()> {
        for code in [0, 7, -1073741510] {
            assert_eq!(code_of(&result_text(Some(code))), Some(code));
        }
        assert_eq!(result_text(None), "timed out\n");
        for text in [
            "",
            "\n",
            "7",
            "timed out\n",
            "+7\n",
            "07\n",
            " 7\n",
            "7\n7\n",
            "4294967296\n",
            "no\n",
        ] {
            assert_eq!(code_of(text), None, "{text:?}");
        }
        let (folder, request) = prepared("read", "tool")?;
        assert_eq!(read_result(&request.result), None);
        std::fs::write(&request.result, "3\n")?;
        assert_eq!(read_result(&request.result), Some(3));
        std::fs::remove_dir_all(folder)
    }

    #[test]
    fn the_started_marker_lies_next_to_the_result() {
        let result = Path::new("run").join("result").join("code");
        assert_eq!(started_path(&result), result.with_file_name("code.started"));
    }

    #[test]
    fn a_failed_run_leaves_no_result() -> io::Result<()> {
        let (folder, mut request) = prepared("failed", "tool")?;
        request.run_sid = "no sid".to_string();
        std::fs::write(&request.result, "0\n")?;
        std::fs::write(started_path(&request.result), "")?;
        assert!(run_request(&written(&folder, &request)?).is_err());
        assert!(!request.result.exists());
        assert!(!started_path(&request.result).exists());
        std::fs::remove_dir_all(folder)
    }

    #[cfg(windows)]
    #[test]
    fn cmd_runs_on_a_desktop_and_gives_its_code_or_times_out() -> io::Result<()> {
        use kapel_winsandbox::desktop::Desktop;
        use kapel_winsandbox::sid::Sid;

        let user = Sid::current_user()?.to_text()?;
        let desktop = Desktop::create(&user, &[&Sid::current_logon()?.to_text()?])?;
        let root = std::env::var("SystemRoot").map_err(io::Error::other)?;
        let long = format!(r"{root}\System32\ping.exe -n 60 127.0.0.1");
        for (name, command, limit, code) in [("exit", "echo made&exit 7", 60, Some(7)), ("long", &long, 2, None)] {
            let (folder, mut request) = prepared(name, &format!(r"{root}\System32\cmd.exe /d /c {command}"))?;
            request.environment = vec![("SystemRoot".to_string(), root.clone())];
            // Without the station: a test session may have another one than the interactive `WinSta0`.
            request.desktop = desktop.name().trim_start_matches(r"WinSta0\").to_string();
            request.limit_secs = limit;
            // The console host of the step may hold its working folder for a moment after the job is empty.
            request.folder = std::env::temp_dir();
            run_request(&written(&folder, &request)?)?;
            assert_eq!(std::fs::read_to_string(&request.result)?, result_text(code));
            assert_eq!(read_result(&request.result), code);
            assert!(started_path(&request.result).exists());
            assert!(code.is_none() || std::fs::read_to_string(&request.output)?.contains("made"));
            std::fs::remove_dir_all(folder)?;
        }
        Ok(())
    }
}
