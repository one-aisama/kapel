//! Starts a process that does not belong to its caller, so a client never owns the core (R-010).

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// The hidden subcommand of `kapel` that `start_core` runs on Windows.
pub const RELAY: &str = "relay-serve";
/// What the relay gets: program, serve arguments (a JSON array), log and the file for the answer.
const VARS: [&str; 4] = [
    "KAPEL_RELAY_PROGRAM",
    "KAPEL_RELAY_ARGS",
    "KAPEL_RELAY_LOG",
    "KAPEL_RELAY_PID",
];
/// The caller's `PSModulePath` on its way to the core; absent when the caller has none.
const MODULES: &str = "KAPEL_RELAY_MODULES";
/// Fixed text without values. With no redirect and no `-NoNewWindow` it is a shell launch, which passes no handles.
const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; \
    Start-Process -FilePath $env:KAPEL_RELAY_PROGRAM -ArgumentList 'relay-serve' -WindowStyle Hidden";

/// A core just started: its process id and, where the caller is its parent, the process itself.
pub struct Started {
    pub pid: u32,
    child: Option<Child>,
    image: String,
}

impl Started {
    /// False once the process is known to have exited; a relayed core cannot be watched.
    pub fn may_be_running(&mut self) -> bool {
        self.child.as_mut().is_none_or(|c| matches!(c.try_wait(), Ok(None)))
    }

    /// Ends the process; fails harmlessly on one that has already exited.
    pub fn kill(self) {
        match self.child {
            Some(mut child) => {
                drop(child.kill());
                drop(child.wait());
            }
            None => {
                let mut kill = Command::new("taskkill");
                kill.args(taskkill_args(self.pid, &self.image));
                drop(kill.output());
            }
        }
    }
}

fn image_name(program: &Path) -> String {
    let name = program.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// What `taskkill` gets: the filter keeps it off another program that has taken over `pid`.
fn taskkill_args(pid: u32, image: &str) -> [String; 5] {
    let filter = format!("IMAGENAME eq {image}");
    ["/F", "/PID", &pid.to_string(), "/FI", &filter].map(String::from)
}

/// Starts the core `program`; on Windows through the relay, as std would pass the caller's pipe handles on to it.
pub fn start_core(program: &Path, args: &[OsString], log: &Path, deadline: Instant) -> io::Result<Started> {
    if !cfg!(windows) {
        let child = spawn_detached(program, args, log)?;
        return Ok(Started {
            pid: child.id(),
            child: Some(child),
            image: image_name(program),
        });
    }
    // A name of its own for every start, so the answer of an earlier one is never read.
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let nonce = since.map_err(io::Error::other)?.as_nanos();
    let answer = log.with_file_name(format!("core-{}-{nonce}.pid", std::process::id()));
    let words: Vec<&str> = args.iter().map(|a| unicode(a.as_ref())).collect::<io::Result<_>>()?;
    let words = serde_json::to_string(&words)?;
    let values = [unicode(program)?, &words, unicode(log)?, unicode(&answer)?];
    let root = std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("SystemRoot is not set"))?;
    let shell = PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let mut command = Command::new(shell);
    command.args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT]);
    // The module path of a newer PowerShell among the callers would break this one.
    command.env_remove("PSModulePath").envs(VARS.into_iter().zip(values));
    // The core still gets the caller's module path, through the relay.
    match std::env::var_os("PSModulePath") {
        Some(modules) => command.env(MODULES, modules),
        None => command.env_remove(MODULES),
    };
    let run = command.output()?;
    if !run.status.success() {
        let message = String::from_utf8_lossy(&run.stderr);
        return Err(io::Error::other(format!("PowerShell failed: {}", message.trim())));
    }
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&answer) {
            // A file that stays behind must not fail a start whose core is already running.
            drop(std::fs::remove_file(&answer));
            // The text is the process id, or why the relay has none.
            let pid = text.parse().map_err(|_| io::Error::other(text))?;
            let image = image_name(program);
            return Ok(Started {
                pid,
                child: None,
                image,
            });
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(io::Error::other("the relay did not answer"))
}

fn unicode(path: &Path) -> io::Result<&str> {
    path.to_str()
        .ok_or_else(|| io::Error::other(format!("not Unicode: {}", path.display())))
}

/// The relay: starts the core that the variables describe and answers with its process id.
pub fn relay() -> io::Result<()> {
    let var = |name| std::env::var(name).map_err(io::Error::other);
    let [program, args, log, answer] = VARS.map(var);
    let args: Vec<String> = serde_json::from_str(&args?)?;
    let args: Vec<OsString> = args.into_iter().map(OsString::from).collect();
    let answer = PathBuf::from(answer?);
    let hidden = VARS.into_iter().chain([MODULES]).map(|name| (name, None));
    // PowerShell has put its own module path here; the core gets the caller's, or none.
    let env: Vec<_> = hidden.chain([("PSModulePath", std::env::var_os(MODULES))]).collect();
    let text = spawn_with(Path::new(&program?), &args, Path::new(&log?), &env)
        .map_or_else(|e| e.to_string(), |child| child.id().to_string());
    // Renamed into place, so the reader never sees a part of it.
    let part = answer.with_extension("part");
    std::fs::write(&part, text)?;
    std::fs::rename(part, answer)
}

/// Spawns `program` apart from the caller's process group, with no input and both outputs appended to `log`.
pub fn spawn_detached(program: &Path, args: &[OsString], log: &Path) -> io::Result<Child> {
    spawn_with(program, args, log, &[])
}

/// `spawn_detached` with each `env` variable set in the child's environment, or left out of it when it has no value.
fn spawn_with(program: &Path, args: &[OsString], log: &Path, env: &[(&str, Option<OsString>)]) -> io::Result<Child> {
    let out = OpenOptions::new().create(true).append(true).open(log)?;
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command.stdout(out.try_clone()?).stderr(out);
    // A Ctrl-C or hangup aimed at the caller's group does not reach the child.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        );
    }
    command.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taskkill_is_limited_to_the_image_of_the_started_program() {
        let image = image_name(Path::new("some dir/kapel.exe"));
        assert_eq!(
            taskkill_args(42, &image),
            ["/F", "/PID", "42", "/FI", "IMAGENAME eq kapel.exe"]
        );
    }
}
