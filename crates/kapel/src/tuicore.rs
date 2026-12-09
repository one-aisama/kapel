//! The core as `kapel tui` reaches it: connects when it answers and starts it detached (R-125, R-010).

use crate::detach::{Started, start_core};
use kapel_core::channel::{self, UnixStream};
use kapel_core::client::CoreLink;
use kapel_core::protocol::{PROTOCOL_VERSION, Request, Response};
use kapel_link::Query;
use kapel_tui::linkcache::LinkCache;
use kapel_tui::live::Live;
use kapel_tui::nocore::CoreAccess;
use kapel_tui::source::Source;
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Longest one request of the interface waits for the core.
const REQUEST_WAIT: Duration = Duration::from_secs(5);

/// The core of one journal and socket; `program` names the `kapel` executable to start it with.
pub struct TuiCore {
    pub program: fn() -> io::Result<PathBuf>,
    pub journal: PathBuf,
    pub socket: PathBuf,
    /// Set by `connect`: the socket connected and the health request got no answer.
    pub busy: bool,
    /// The core started by `begin_start` that has not answered yet, with the moment of the start.
    pub pending: Option<(Started, Instant)>,
}

impl CoreAccess for TuiCore {
    fn connect(&mut self) -> Option<Box<dyn Source>> {
        // `CoreLink` does not tell a silent core from one that answers with an error, so the health request goes here.
        let reply = channel::connect(&self.socket).ok().map(health_reply);
        self.busy = matches!(reply, Some(None));
        let Response::Page { .. } = serde_json::from_str(&reply??).ok()? else {
            return None;
        };
        if let Some((core, _)) = self.pending.take() {
            core.reap();
        }
        let link = CoreLink::new(self.socket.clone(), REQUEST_WAIT);
        Some(Box::new(Live::new(Box::new(LinkCache::new(link)))))
    }

    fn busy(&mut self) -> bool {
        self.busy
    }

    fn alive(&mut self) -> bool {
        UnixStream::connect(&self.socket).is_ok()
    }

    fn start(&mut self) -> Result<(), String> {
        if UnixStream::connect(&self.socket).is_ok() {
            return Ok(());
        }
        let log = self.journal.with_file_name("core.log");
        (self.program)()
            .and_then(|program| launch(&program, &self.journal, &self.socket, &[], &log))
            .map(drop)
            .map_err(|e| format!("{e}; see {}", log.display()))
    }

    fn begin_start(&mut self) -> Result<(), String> {
        if self.pending.is_some() || UnixStream::connect(&self.socket).is_ok() {
            return Ok(());
        }
        let log = self.journal.with_file_name("core.log");
        let started = (self.program)().and_then(|program| begin(&program, &self.journal, &self.socket, &[], &log));
        self.pending = Some((
            started.map_err(|e| format!("{e}; see {}", log.display()))?,
            Instant::now(),
        ));
        Ok(())
    }

    fn starting_secs(&self) -> Option<u64> {
        self.pending.as_ref().map(|(_, at)| at.elapsed().as_secs())
    }

    fn start_failed(&mut self) -> Option<String> {
        let (core, at) = self.pending.as_mut()?;
        let timed_out = core.may_be_running();
        // A core that owns its socket is alive, however busy; only a missing socket is a failure.
        if timed_out && (at.elapsed() < SOCKET_WAIT || UnixStream::connect(&self.socket).is_ok()) {
            return None;
        }
        let (core, _) = self.pending.take()?;
        if timed_out {
            core.kill();
        }
        Some(failure(timed_out, &log_tail(&self.journal.with_file_name("core.log"))))
    }
}

/// Sends the health request on `stream`; the reply that follows the hello, or the line that came in place of the hello.
/// `None`: no reply came, by a timeout or a close.
fn health_reply(mut stream: UnixStream) -> Option<String> {
    stream.set_read_timeout(Some(REQUEST_WAIT)).ok()?;
    stream.set_write_timeout(Some(REQUEST_WAIT)).ok()?;
    let version = PROTOCOL_VERSION;
    let hello = serde_json::to_string(&Request::Hello { version }).ok()?;
    let query = Query::Health;
    let health = serde_json::to_string(&Request::Page { query }).ok()?;
    writeln!(stream, "{hello}\n{health}").ok()?;
    stream.shutdown(Shutdown::Write).ok()?;
    let mut lines = BufReader::new(stream).lines();
    let first = lines.next()?.ok()?;
    match serde_json::from_str(&first) {
        Ok(Response::Hello { .. }) => lines.next()?.ok(),
        _ => Some(first),
    }
}

/// The arguments of `serve`: the journal, the socket and a `--project` per folder of `projects`.
fn serve_args(journal: &Path, socket: &Path, projects: &[PathBuf]) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "serve".into(),
        "--journal".into(),
        journal.into(),
        "--socket".into(),
        socket.into(),
    ];
    for project in projects {
        args.extend(["--project".into(), project.into()]);
    }
    args
}

/// Longest `launch` waits for the socket of a core that keeps running (a big journal takes long to read).
const SOCKET_WAIT: Duration = Duration::from_secs(120);
/// Most lines of the core log that an error shows.
const TAIL_LINES: usize = 10;

/// The last lines (at most `TAIL_LINES`) of the log file; empty when the file is missing or empty.
pub fn log_tail(log: &Path) -> String {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
}

/// The path without the ' (deleted)' suffix that Linux adds to the image of a program replaced while it runs.
fn strip_replaced(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|name| name.strip_suffix(" (deleted)")) {
        Some(kept) => PathBuf::from(kept),
        None => path,
    }
}

/// The installed `kapel` program: the running image, or its path after an upgrade replaced it; it must exist.
pub fn installed_program() -> io::Result<PathBuf> {
    existing(strip_replaced(std::env::current_exe()?))
}

/// The path when it is a file, else a not-found error that names it.
fn existing(path: PathBuf) -> io::Result<PathBuf> {
    if path.is_file() {
        Ok(path)
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("program {} does not exist", path.display()),
        ))
    }
}

/// Starts `serve` of `program` for the `projects` and waits for its socket while the core lives, up to `SOCKET_WAIT`;
/// a core that is still not there then is killed. An error holds the tail of the core log. Prints nothing.
pub fn launch(program: &Path, journal: &Path, socket: &Path, projects: &[PathBuf], log: &Path) -> io::Result<u32> {
    let mut core = begin(program, journal, socket, projects, log)?;
    let deadline = Instant::now() + SOCKET_WAIT;
    // The deadline is checked after a try, so a core that comes up at the last moment is still taken.
    while core.may_be_running() {
        if UnixStream::connect(socket).is_ok() {
            let pid = core.pid;
            core.reap();
            return Ok(pid);
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let timed_out = core.may_be_running();
    if timed_out {
        core.kill();
    }
    Err(io::Error::other(failure(timed_out, &log_tail(log))))
}

/// Starts `serve` of `program` for the `projects` and returns at once.
fn begin(program: &Path, journal: &Path, socket: &Path, projects: &[PathBuf], log: &Path) -> io::Result<Started> {
    for dir in [journal.parent(), socket.parent()].into_iter().flatten() {
        std::fs::create_dir_all(dir)?;
    }
    let args = serve_args(journal, socket, projects);
    // Windows gets longer for the relay answer: the start goes through PowerShell, which is slow to start.
    let relay_deadline = Instant::now() + Duration::from_secs(if cfg!(windows) { 20 } else { 5 });
    start_core(program, &args, log, relay_deadline)
}

/// Why a core did not come up, with the log `tail`.
fn failure(timed_out: bool, tail: &str) -> String {
    let why = if timed_out { "did not answer in time" } else { "stopped" };
    if tail.is_empty() {
        format!("the core {why}")
    } else {
        format!("the core {why}:\n{tail}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::channel::{UnixListener, owner_only};
    use std::io::BufRead;

    #[test]
    fn replaced_image_name_loses_its_suffix() {
        assert_eq!(
            strip_replaced(PathBuf::from("x/kapel (deleted)")),
            PathBuf::from("x/kapel")
        );
        assert_eq!(strip_replaced(PathBuf::from("x/kapel")), PathBuf::from("x/kapel"));
    }

    #[test]
    fn installed_program_is_an_existing_file() -> io::Result<()> {
        assert!(installed_program()?.is_file());
        Ok(())
    }

    #[test]
    fn missing_program_error_names_the_path() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "missing")?;
        let missing = dir.join("kapel");
        let Err(err) = existing(missing.clone()) else {
            return Err(io::Error::other("a missing file was accepted"));
        };
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(err.to_string().contains(&missing.display().to_string()));
        Ok(())
    }

    fn core_at(dir: &TestDir) -> TuiCore {
        TuiCore {
            program: std::env::current_exe,
            journal: dir.join("j.jsonl"),
            socket: dir.join("s.sock"),
            busy: false,
            pending: None,
        }
    }

    /// Takes one client within `REQUEST_WAIT`, reads its request lines, writes `reply` and closes.
    fn answer_once(listener: &UnixListener, socket: &Path, reply: &str) -> io::Result<()> {
        listener.set_nonblocking(true)?;
        let deadline = Instant::now() + REQUEST_WAIT;
        let mut stream = loop {
            match listener.accept() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                taken => break taken?.0,
            }
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(REQUEST_WAIT))?;
        stream.set_write_timeout(Some(REQUEST_WAIT))?;
        channel::admit(&mut stream, socket)?;
        // The request is the hello line and one more; the client may not close its side.
        let mut reader = BufReader::new(&stream);
        for _ in 0..2 {
            reader.read_line(&mut String::new())?;
        }
        stream.write_all(reply.as_bytes())?;
        stream.shutdown(Shutdown::Write)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_core_that_has_stopped_is_not_left_defunct() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "reap")?;
        let program = dir.join("core.sh");
        crate::testdir::write_exec(&program, "#!/bin/sh\nsleep 0.3\n")?;
        let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
        let _listener = UnixListener::bind(&socket)?;
        owner_only(&socket)?;
        let pid = launch(&program, &journal, &socket, &[], &dir.join("core.log"))?;
        let mut core = TuiCore {
            socket,
            ..core_at(&dir)
        };
        let state = || std::fs::read_to_string(format!("/proc/{pid}/stat")).ok();
        let deadline = Instant::now() + Duration::from_secs(5);
        while state().is_some() && Instant::now() < deadline {
            assert!(core.alive());
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(state().is_none(), "the stopped core is still there: {:?}", state());
        Ok(())
    }

    #[cfg(unix)]
    fn exiting_core() -> io::Result<PathBuf> {
        Ok(std::env::temp_dir().join(format!("kapel-exiting-core-{}.sh", std::process::id())))
    }

    #[cfg(unix)]
    fn counting_core() -> io::Result<PathBuf> {
        Ok(std::env::temp_dir().join(format!("kapel-counting-core-{}.sh", std::process::id())))
    }

    #[cfg(unix)]
    #[test]
    fn a_started_core_that_exits_gives_its_log_as_failure() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "begin-exits")?;
        let script = exiting_core()?;
        crate::testdir::write_exec(&script, "#!/bin/sh\necho start failed: journal is broken\n")?;
        let mut core = TuiCore {
            program: exiting_core,
            ..core_at(&dir)
        };
        core.begin_start().map_err(io::Error::other)?;
        assert!(core.starting_secs().is_some());
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut failed = core.start_failed();
        while failed.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            failed = core.start_failed();
        }
        drop(std::fs::remove_file(script));
        let text = failed.unwrap_or_default();
        assert!(text.contains("start failed: journal is broken"), "{text}");
        assert!(core.starting_secs().is_none());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_second_begin_start_while_pending_starts_no_second_core() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "begin-twice")?;
        let script = counting_core()?;
        crate::testdir::write_exec(&script, "#!/bin/sh\necho x >> \"$0.count\"\nsleep 3\n")?;
        let mut core = TuiCore {
            program: counting_core,
            ..core_at(&dir)
        };
        core.begin_start().map_err(io::Error::other)?;
        core.begin_start().map_err(io::Error::other)?;
        std::thread::sleep(Duration::from_millis(700));
        let count = script.with_extension("sh.count");
        let starts = std::fs::read_to_string(&count).unwrap_or_default().lines().count();
        drop(std::fs::remove_file(script));
        drop(std::fs::remove_file(count));
        assert_eq!(starts, 1);
        assert!(core.start_failed().is_none());
        Ok(())
    }

    #[test]
    fn log_tail_keeps_the_last_ten_lines() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "tail")?;
        let log = dir.join("core.log");
        assert_eq!(log_tail(&log), "");
        let text: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        std::fs::write(&log, text)?;
        let tail = log_tail(&log);
        assert_eq!(tail.lines().count(), 10);
        assert!(tail.starts_with("line 21") && tail.ends_with("line 30"), "{tail}");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_core_that_exits_at_once_shows_its_log() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "exits")?;
        let program = dir.join("core.sh");
        crate::testdir::write_exec(&program, "#!/bin/sh\necho start failed: journal is broken\n")?;
        let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
        let failure = launch(&program, &journal, &socket, &[], &dir.join("core.log")).err();
        let text = failure.map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("start failed: journal is broken"), "{text}");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_core_that_lives_is_waited_for_past_five_seconds() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "slow")?;
        let program = dir.join("core.sh");
        crate::testdir::write_exec(&program, "#!/bin/sh\nsleep 30\n")?;
        let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
        let log = dir.join("core.log");
        let pid = std::thread::scope(|scope| {
            let binder = scope.spawn(|| -> io::Result<UnixListener> {
                std::thread::sleep(Duration::from_secs(7));
                let listener = UnixListener::bind(&socket)?;
                owner_only(&socket)?;
                Ok(listener)
            });
            let pid = launch(&program, &journal, &socket, &[], &log);
            drop(binder.join());
            pid
        })?;
        let alive = std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok();
        drop(std::process::Command::new("kill").arg(pid.to_string()).status());
        assert!(alive, "the core was killed");
        Ok(())
    }

    #[test]
    fn the_core_gets_a_project_argument_per_folder() {
        let (journal, socket) = (Path::new("j"), Path::new("s"));
        let none = serve_args(journal, socket, &[]);
        assert_eq!(none, ["serve", "--journal", "j", "--socket", "s"].map(OsString::from));
        let two = serve_args(journal, socket, &["a".into(), "b".into()]);
        assert_eq!(two[5..], ["--project", "a", "--project", "b"].map(OsString::from));
    }

    #[test]
    fn only_a_core_that_accepts_and_never_answers_is_busy() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "busy")?;
        let mut core = core_at(&dir);
        assert!(core.connect().is_none() && !core.busy());
        // The system takes the connection into the queue; the health request ends at `REQUEST_WAIT`.
        let listener = UnixListener::bind(&core.socket)?;
        owner_only(&core.socket)?;
        assert!(core.connect().is_none() && core.busy());
        // The answer is that of the last connect, also after the core has gone.
        drop(listener);
        channel::remove(&core.socket)?;
        assert!(core.busy());
        assert!(core.connect().is_none() && !core.busy());
        Ok(())
    }

    #[test]
    fn a_close_without_a_reply_is_busy_and_an_error_reply_is_not() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "reply")?;
        let mut core = core_at(&dir);
        let listener = UnixListener::bind(&core.socket)?;
        owner_only(&core.socket)?;
        let hello = "{\"type\":\"hello\",\"version\":1,\"core\":\"c\"}\n";
        let error = "{\"type\":\"error\",\"code\":\"unavailable\",\"message\":\"m\"}\n";
        let cases = [
            (String::new(), true),
            (error.to_owned(), false),
            (hello.to_owned(), true),
            (format!("{hello}{error}"), false),
        ];
        for (reply, busy) in cases {
            let socket = core.socket.clone();
            std::thread::scope(|scope| {
                let stand_in = scope.spawn(|| answer_once(&listener, &socket, &reply));
                assert!(core.connect().is_none());
                assert_eq!(core.busy(), busy, "{reply}");
                stand_in.join().map_err(|_| io::Error::other("the stand-in panicked"))?
            })?;
        }
        Ok(())
    }
}
