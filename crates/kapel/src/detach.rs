//! Starts a process that does not belong to its caller, so a client never owns the core (R-010).

use std::env::VarError;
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
/// How long the relay waits for its answer to be collected: well past the whole wait of `kapel start`.
const UNCOLLECTED: Duration = Duration::from_secs(60);
/// The longest `start_core` goes on trying to remove an answer that another process holds.
const REMOVAL: Duration = Duration::from_secs(5);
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

    /// Lets the core run on; a thread waits for it, so it does not stay defunct when it stops.
    pub fn reap(self) {
        if let Some(mut child) = self.child {
            std::thread::spawn(move || drop(child.wait()));
        }
    }

    /// Ends the process; fails harmlessly on one that has already exited.
    pub fn kill(self) {
        match self.child {
            Some(mut child) => stop(&mut child),
            None => {
                let mut kill = Command::new("taskkill");
                kill.args(taskkill_args(self.pid, &self.image));
                drop(kill.output());
            }
        }
    }
}

/// Kills and reaps `child`; fails harmlessly on one that has already exited.
fn stop(child: &mut Child) {
    drop(child.kill());
    drop(child.wait());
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
    apply_env(&mut command, &shell_env(values, std::env::var_os("PSModulePath")));
    let run = command.output()?;
    if !run.status.success() {
        let message = String::from_utf8_lossy(&run.stderr);
        return Err(io::Error::other(format!("PowerShell failed: {}", message.trim())));
    }
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&answer) {
            // The text is the process id, or why the relay has none.
            let pid = text.parse().map_err(|_| io::Error::other(text));
            // Only a relay with a core waits. A new file tells it even while someone holds the answer.
            if pid.is_ok() {
                drop(std::fs::File::create_new(marker_path(&answer)));
            }
            // A file that stays behind must not fail a start whose core is already running.
            let limit = retry_limit(deadline.saturating_duration_since(Instant::now()));
            drop(remove_retrying(limit, || std::fs::remove_file(&answer)));
            let pid = pid?;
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

/// Variables to set in a child's environment, or to leave out of it when they have no value.
type EnvChanges = Vec<(&'static str, Option<OsString>)>;

/// What changes for the shell that starts the relay; `modules` is the caller's `PSModulePath`.
fn shell_env(values: [&str; 4], modules: Option<OsString>) -> EnvChanges {
    let values = values.map(|value| Some(OsString::from(value)));
    // The module path of a newer PowerShell among the callers would break this one.
    // The core still gets the caller's module path, through the relay.
    let paths = [("PSModulePath", None), (MODULES, modules)];
    paths.into_iter().chain(VARS.into_iter().zip(values)).collect()
}

/// What changes from the relay to the core; `modules` is what the relay got in `MODULES`.
fn core_env(modules: Option<OsString>) -> EnvChanges {
    let hidden = VARS.into_iter().chain([MODULES]).map(|name| (name, None));
    // PowerShell has put its own module path here; the core gets the caller's, or none.
    hidden.chain([("PSModulePath", modules)]).collect()
}

fn apply_env(command: &mut Command, env: &[(&str, Option<OsString>)]) {
    for (name, value) in env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
}

/// The empty file next to `answer` by which `start_core` says that it has the process id.
fn marker_path(answer: &Path) -> PathBuf {
    answer.with_extension("collected")
}

/// The limit for removing the answer when `left` remains before the start deadline: the rest is for the core's socket.
fn retry_limit(left: Duration) -> Duration {
    (left / 4).min(REMOVAL)
}

/// Runs `remove` until it succeeds or finds the file gone, with short pauses; after `limit` returns its last error.
fn remove_retrying(limit: Duration, mut remove: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let deadline = Instant::now() + limit;
    loop {
        match remove() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            result => return result,
        }
    }
}

fn unicode(path: &Path) -> io::Result<&str> {
    path.to_str()
        .ok_or_else(|| io::Error::other(format!("not Unicode: {}", path.display())))
}

/// The relay: starts the core that the variables describe, answers with its process id and waits for that to be read.
pub fn relay() -> io::Result<()> {
    relay_from(|name| std::env::var(name), std::env::var_os(MODULES), UNCOLLECTED)
}

/// `relay` with the variables read by `read`.
fn relay_from(
    read: impl Fn(&str) -> Result<String, VarError>,
    modules: Option<OsString>,
    limit: Duration,
) -> io::Result<()> {
    let var = |name| read(name).map_err(|e| io::Error::other(format!("{name}: {e}")));
    let [program, args, log, answer] = VARS.map(var);
    let answer = PathBuf::from(answer?);
    answer_with([program, args, log], modules, &answer, limit)
}

/// The relay once the answer path is known: whatever fails before there is a core is the answer.
fn answer_with(
    values: [io::Result<String>; 3],
    modules: Option<OsString>,
    answer: &Path,
    limit: Duration,
) -> io::Result<()> {
    let started = launch(values, modules);
    let text = match &started {
        Ok(child) => child.id().to_string(),
        Err(e) => e.to_string(),
    };
    // Renamed into place, so the reader never sees a part of it.
    let part = answer.with_extension("part");
    let written = std::fs::write(&part, text).and_then(|()| std::fs::rename(part, answer));
    if let Ok(mut child) = started {
        match written {
            Ok(()) => await_collection(&mut child, answer, limit),
            // Nobody can learn of this core.
            Err(_) => stop(&mut child),
        }
    }
    written
}

/// Starts the core from the program, the serve arguments and the log.
fn launch([program, args, log]: [io::Result<String>; 3], modules: Option<OsString>) -> io::Result<Child> {
    let args: Vec<String> = serde_json::from_str(&args?)?;
    let args: Vec<OsString> = args.into_iter().map(OsString::from).collect();
    spawn_with(Path::new(&program?), &args, Path::new(&log?), &core_env(modules))
}

/// Returns once `answer` is collected: removed, or its marker made; then removes both as far as it can.
/// After `limit` removes the answer itself and stops the core nobody collected.
/// The caller holds `child`, so its process id cannot have passed to another process.
fn await_collection(child: &mut Child, answer: &Path, limit: Duration) {
    let marker = marker_path(answer);
    let marked = || matches!(marker.try_exists(), Ok(true));
    let deadline = Instant::now() + limit;
    while !matches!(answer.try_exists(), Ok(false)) && !marked() {
        // Reaps a core that exits during the wait.
        drop(child.try_wait());
        if Instant::now() >= deadline {
            // A file gone or a marker made just now means it was collected after all.
            let gone = matches!(std::fs::remove_file(answer), Err(e) if e.kind() == io::ErrorKind::NotFound);
            if !gone && !marked() {
                stop(child);
                return;
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(std::fs::remove_file(answer));
    drop(std::fs::remove_file(&marker));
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
    apply_env(&mut command, env);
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

    /// An answer path of one test; on drop, also after a failed assert, removes what may be there.
    struct TempAnswer(PathBuf);

    impl TempAnswer {
        fn new(test: &str) -> Self {
            let name = format!("kapel-relay-{}-{test}.pid", std::process::id());
            Self(std::env::temp_dir().join(name))
        }
    }

    impl Drop for TempAnswer {
        fn drop(&mut self) {
            for path in [&self.0, &marker_path(&self.0), &self.0.with_extension("part")] {
                // A test may have made a directory in place of the answer.
                drop(std::fs::remove_file(path));
                drop(std::fs::remove_dir(path));
            }
        }
    }

    /// A system command that runs far longer than any test here; the test stops it.
    fn idle_child() -> Child {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            ("ping", &["-n", "60", "127.0.0.1"])
        } else {
            ("sleep", &["60"])
        };
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null()).stdout(Stdio::null());
        command.spawn().unwrap()
    }

    #[test]
    fn a_core_nobody_collected_is_stopped_and_its_answer_removed() {
        let temp = TempAnswer::new("uncollected");
        let answer = &temp.0;
        std::fs::write(answer, "1").unwrap();
        let mut child = idle_child();
        await_collection(&mut child, answer, Duration::from_millis(100));
        let exited = matches!(child.try_wait(), Ok(Some(_)));
        stop(&mut child);
        assert!(exited);
        assert!(!answer.exists());
    }

    #[test]
    fn a_collected_answer_leaves_the_core_running_and_ends_the_wait() {
        let temp = TempAnswer::new("collected");
        let answer = &temp.0;
        std::fs::write(answer, "1").unwrap();
        let mut child = idle_child();
        let limit = Duration::from_secs(30);
        let since = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                std::fs::remove_file(answer).unwrap();
            });
            await_collection(&mut child, answer, limit);
        });
        let waited = since.elapsed();
        let running = matches!(child.try_wait(), Ok(None));
        stop(&mut child);
        assert!(running);
        assert!(waited < limit);
    }

    #[test]
    fn a_marker_ends_the_wait_and_keeps_the_core_though_the_answer_stays() {
        let temp = TempAnswer::new("marked");
        let answer = &temp.0;
        // A directory stays through `remove_file` on every system, like a file that another process holds.
        std::fs::create_dir_all(answer).unwrap();
        let marker = marker_path(answer);
        std::fs::write(&marker, "").unwrap();
        let mut child = idle_child();
        let limit = Duration::from_secs(30);
        let since = Instant::now();
        await_collection(&mut child, answer, limit);
        let waited = since.elapsed();
        let running = matches!(child.try_wait(), Ok(None));
        stop(&mut child);
        let stayed = answer.is_dir();
        let left = marker.exists();
        assert!(running);
        assert!(waited < limit);
        assert!(stayed);
        assert!(!left);
    }

    #[test]
    fn a_removal_is_retried_until_it_succeeds() {
        let mut calls = 0;
        let result = remove_retrying(Duration::from_secs(30), || {
            calls += 1;
            match calls {
                1 | 2 => Err(io::ErrorKind::PermissionDenied.into()),
                _ => Ok(()),
            }
        });
        assert!(result.is_ok());
        assert_eq!(calls, 3);
    }

    #[test]
    fn a_removal_that_always_fails_is_given_up_within_the_limit() {
        let mut calls = 0;
        let limit = Duration::from_millis(100);
        let since = Instant::now();
        let result = remove_retrying(limit, || {
            calls += 1;
            Err(io::ErrorKind::PermissionDenied.into())
        });
        assert_eq!(result.map_err(|e| e.kind()), Err(io::ErrorKind::PermissionDenied));
        assert!(calls > 1);
        // Far more than the limit, so a busy machine does not fail the test.
        assert!(since.elapsed() >= limit && since.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_file_already_gone_counts_as_removed() {
        let mut calls = 0;
        let result = remove_retrying(Duration::from_secs(30), || {
            calls += 1;
            Err(io::ErrorKind::NotFound.into())
        });
        assert!(result.is_ok());
        assert_eq!(calls, 1);
    }

    #[test]
    fn a_removal_gets_a_short_part_of_the_time_left_and_nothing_when_none_is_left() {
        assert_eq!(retry_limit(Duration::from_secs(60)), REMOVAL);
        assert_eq!(retry_limit(Duration::from_millis(400)), Duration::from_millis(100));
        assert_eq!(retry_limit(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn an_error_before_there_is_a_core_is_the_answer() {
        let temp = TempAnswer::new("error");
        let answer = &temp.0;
        let values = ["program", "not JSON", "log"].map(|v| Ok(v.to_string()));
        answer_with(values, None, answer, Duration::ZERO).unwrap();
        let text = std::fs::read_to_string(answer).unwrap();
        assert!(text.contains("expected"), "{text}");
    }

    #[test]
    fn a_missing_relay_variable_is_named_in_the_answer() {
        let temp = TempAnswer::new("missing");
        let answer = &temp.0;
        let [program, args, log, pid] = VARS;
        for missing in [program, args, log] {
            let read = |name: &str| match name {
                name if name == missing => Err(VarError::NotPresent),
                name if name == pid => Ok(answer.to_string_lossy().into_owned()),
                name if name == args => Ok("[]".to_string()),
                _ => Ok("unused".to_string()),
            };
            relay_from(read, None, Duration::ZERO).unwrap();
            let text = std::fs::read_to_string(answer).unwrap();
            assert!(text.starts_with(&format!("{missing}: ")), "{text}");
        }
    }

    #[test]
    fn the_shell_carries_the_module_path_of_the_caller_or_removes_the_carrier() {
        for modules in [Some(OsString::from("caller modules")), None] {
            let expected = [
                ("PSModulePath", None),
                ("KAPEL_RELAY_MODULES", modules.clone()),
                ("KAPEL_RELAY_PROGRAM", Some("program".into())),
                ("KAPEL_RELAY_ARGS", Some("args".into())),
                ("KAPEL_RELAY_LOG", Some("log".into())),
                ("KAPEL_RELAY_PID", Some("pid".into())),
            ];
            assert_eq!(shell_env(["program", "args", "log", "pid"], modules), expected);
        }
    }

    #[test]
    fn the_core_gets_the_module_path_of_the_caller_or_none_and_no_relay_variable() {
        for modules in [Some(OsString::from("caller modules")), None] {
            let expected = [
                ("KAPEL_RELAY_PROGRAM", None),
                ("KAPEL_RELAY_ARGS", None),
                ("KAPEL_RELAY_LOG", None),
                ("KAPEL_RELAY_PID", None),
                ("KAPEL_RELAY_MODULES", None),
                ("PSModulePath", modules.clone()),
            ];
            assert_eq!(core_env(modules), expected);
        }
    }
}
