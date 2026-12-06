//! The core as `kapel tui` reaches it: connects when it answers and starts it detached (R-125, R-010).

use crate::detach::start_core;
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
}

impl CoreAccess for TuiCore {
    fn connect(&mut self) -> Option<Box<dyn Source>> {
        // `CoreLink` does not tell a silent core from one that answers with an error, so the health request goes here.
        let reply = channel::connect(&self.socket).ok().map(health_reply);
        self.busy = matches!(reply, Some(None));
        let Response::Page { .. } = serde_json::from_str(&reply??).ok()? else {
            return None;
        };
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

/// Starts `serve` of `program` for the `projects` and waits for its socket; a core that does not get there is killed.
/// Prints nothing.
pub fn launch(program: &Path, journal: &Path, socket: &Path, projects: &[PathBuf], log: &Path) -> io::Result<u32> {
    for dir in [journal.parent(), socket.parent()].into_iter().flatten() {
        std::fs::create_dir_all(dir)?;
    }
    let args = serve_args(journal, socket, projects);
    // Windows gets longer: the start goes through PowerShell, which is slow to start.
    let deadline = Instant::now() + Duration::from_secs(if cfg!(windows) { 20 } else { 5 });
    let mut core = start_core(program, &args, log, deadline)?;
    // The deadline is checked after a try: `start_core` may return at or past it with a healthy core.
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
    core.kill();
    Err(io::Error::other("the core did not start"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::channel::{UnixListener, owner_only};
    use std::io::BufRead;

    fn core_at(dir: &TestDir) -> TuiCore {
        TuiCore {
            program: std::env::current_exe,
            journal: dir.join("j.jsonl"),
            socket: dir.join("s.sock"),
            busy: false,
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
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("kapel-tuicore", "reap")?;
        let program = dir.join("core.sh");
        std::fs::write(&program, "#!/bin/sh\nsleep 0.3\n")?;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))?;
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
