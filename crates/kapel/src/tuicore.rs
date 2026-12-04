//! The core as `kapel tui` reaches it: connects when it answers and starts it detached (R-125, R-010).

use crate::detach::start_core;
use kapel_core::channel::UnixStream;
use kapel_core::client::CoreLink;
use kapel_link::{Link, Query};
use kapel_tui::linkcache::LinkCache;
use kapel_tui::live::Live;
use kapel_tui::nocore::CoreAccess;
use kapel_tui::source::Source;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Longest one request of the interface waits for the core.
const REQUEST_WAIT: Duration = Duration::from_secs(5);

/// The core of one journal and socket; `program` names the `kapel` executable to start it with.
pub struct TuiCore {
    pub program: fn() -> io::Result<PathBuf>,
    pub journal: PathBuf,
    pub socket: PathBuf,
}

impl CoreAccess for TuiCore {
    fn connect(&mut self) -> Option<Box<dyn Source>> {
        let mut link = CoreLink::new(self.socket.clone(), REQUEST_WAIT);
        link.page(&Query::Health).ok()?;
        Some(Box::new(Live::new(Box::new(LinkCache::new(link)))))
    }

    /// A socket that connects after a health request has failed belongs to a busy core.
    fn busy(&mut self) -> bool {
        UnixStream::connect(&self.socket).is_ok()
    }

    fn start(&mut self) -> Result<(), String> {
        if UnixStream::connect(&self.socket).is_ok() {
            return Ok(());
        }
        let log = self.journal.with_file_name("core.log");
        (self.program)()
            .and_then(|program| launch(&program, &self.journal, &self.socket, &log))
            .map(drop)
            .map_err(|e| format!("{e}; see {}", log.display()))
    }
}

/// Starts `serve` of `program` and waits for its socket; a core that does not get there is killed. Prints nothing.
pub fn launch(program: &Path, journal: &Path, socket: &Path, log: &Path) -> io::Result<u32> {
    for dir in [journal.parent(), socket.parent()].into_iter().flatten() {
        std::fs::create_dir_all(dir)?;
    }
    let args = [
        "serve".into(),
        "--journal".into(),
        journal.into(),
        "--socket".into(),
        socket.into(),
    ];
    // Windows gets longer: the start goes through PowerShell, which is slow to start.
    let deadline = Instant::now() + Duration::from_secs(if cfg!(windows) { 20 } else { 5 });
    let mut core = start_core(program, &args, log, deadline)?;
    // The deadline is checked after a try: `start_core` may return at or past it with a healthy core.
    while core.may_be_running() {
        if UnixStream::connect(socket).is_ok() {
            return Ok(core.pid);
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

    #[test]
    fn only_a_core_that_accepts_and_never_answers_is_busy() -> io::Result<()> {
        let dir = TestDir::new("kapel-tuicore", "busy")?;
        let mut core = TuiCore {
            program: std::env::current_exe,
            journal: dir.join("j.jsonl"),
            socket: dir.join("s.sock"),
        };
        assert!(core.connect().is_none() && !core.busy());
        // The system takes the connections into the queue; the health request ends at `REQUEST_WAIT`.
        let _listener = UnixListener::bind(&core.socket)?;
        owner_only(&core.socket)?;
        assert!(core.connect().is_none() && core.busy());
        Ok(())
    }
}
