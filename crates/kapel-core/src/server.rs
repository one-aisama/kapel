//! Local socket server of the core and a sync client helper, on Linux and Windows.

use crate::channel::{self, UnixListener, UnixStream};
use crate::codec::encode_line;
use crate::core::Core;
use crate::failures::core_stopped_cleanly;
use crate::handler::{Answer, Session, answer_line, finish_lines, later_lines, pending_events};
use crate::pages::{NoPages, Pages};
use crate::peer::is_agent_client;
use crate::protocol::PROTOCOL_VERSION;
use crate::turnmark;
use std::io::{self, BufRead, BufReader, Write};
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How often a client loop and the accept loop look at the stop flag.
const POLL: Duration = Duration::from_millis(20);
/// Longest wait for a client to take a write.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long no request may wait before a yield that let one in takes the core back.
const QUIET: Duration = Duration::from_millis(10);

fn busy(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

fn timed_out(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

/// An accept error of one connection that closed too early, or of an interrupted call: the listener itself still works.
fn transient_accept(e: &io::Error) -> bool {
    use io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted};
    matches!(e.kind(), ConnectionAborted | ConnectionReset | Interrupted)
}

/// Writes `lines` in blocking mode; the stream is non-blocking again afterwards.
fn send(out: &mut UnixStream, lines: &[String]) -> io::Result<()> {
    if lines.is_empty() {
        return Ok(());
    }
    out.set_nonblocking(false)?;
    for l in lines {
        out.write_all(l.as_bytes())?;
    }
    out.set_nonblocking(true)
}

/// Serves one admitted client until it disconnects or `stop` is set: answers, then the events it subscribed to.
/// After the client's `stop` command was recorded, it writes the ack and then sets `stop`.
fn serve_client(
    core: &Mutex<Core>,
    pages: &Mutex<Box<dyn Pages>>,
    waiting: &AtomicUsize,
    mut stream: UnixStream,
    socket: &Path,
    stop: &AtomicBool,
) -> io::Result<()> {
    channel::admit(&mut stream, socket)?;
    let agent = is_agent_client(&stream);
    // No receive timeout: on Windows a timed-out receive leaves the socket state indeterminate. The reader is a clone of
    // this socket and shares its mode: non-blocking for the reads, blocking for the writes.
    stream.set_nonblocking(true)?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream;
    let mut session = Session {
        agent,
        ..Session::default()
    };
    let mut line = Vec::new();
    // Raised while a received line is still unanswered, so that a tick at a yield point does not take the core back.
    let mut queued = None;
    while !stop.load(Ordering::Relaxed) {
        // A partial line stays in `line` for the next round.
        let (complete, idle) = match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => (line.ends_with(b"\n"), false),
            Err(e) if timed_out(&e) => (false, true),
            Err(e) => return Err(e),
        };
        let mut answer = Answer::Now(Vec::new());
        // The events of a quick answer are taken under the lock that answered it: a request waits for the core once.
        let mut events = None;
        if complete {
            let text = std::str::from_utf8(&line).unwrap_or("invalid utf-8\n");
            // Lock order: always the core first, then the hook.
            let mut core = lock_core(core, waiting)?;
            let next = reader.buffer().contains(&b'\n').then(|| Waiting::new(waiting));
            drop(std::mem::replace(&mut queued, next));
            let mut pages = pages.lock().map_err(busy)?;
            let _request = turnmark::part("request");
            answer = answer_line(&mut core, &mut session, text, pages.as_mut());
            line.clear();
            if matches!(answer, Answer::Now(_)) {
                let _part = turnmark::part("request events");
                events = Some(pending_events(&core, &mut session));
            }
        }
        // A slow page or the slow part of an action runs here, with both locks released.
        let mut lines = match answer {
            Answer::Now(lines) => lines,
            Answer::Later(later) => later_lines(later),
            Answer::ActLater(slow) => {
                let _part = turnmark::part("request slow part");
                let finish = slow();
                let mut core = lock_core(core, waiting)?;
                let lines = finish_lines(&mut core, finish);
                let _part = turnmark::part("request events");
                events = Some(pending_events(&core, &mut session));
                lines
            }
        };
        let events = match events {
            Some(events) => events,
            None => {
                let _part = turnmark::part("request events");
                pending_events(&*lock_core(core, waiting)?, &mut session)
            }
        };
        lines.extend(events.iter().filter_map(|r| encode_line(r).ok()));
        let sent = send(&mut out, &lines);
        // Also after a failed write: the command is already recorded.
        if session.stop_requested {
            stop.store(true, Ordering::Relaxed);
        }
        sent?;
        if idle {
            std::thread::sleep(POLL);
        }
    }
    // On Windows a client was seen to get a reset, not the end of the stream, when the handles were only dropped.
    // The error is ignored: the client may already be gone.
    drop(out.shutdown(std::net::Shutdown::Write));
    Ok(())
}

/// Sets the stop flag when dropped: also when a panic of the tick unwinds and poisons the lock.
struct StopOnDrop<'a>(&'a AtomicBool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
thread_local! {
    /// The `lock_core` calls of this thread.
    static CORE_LOCKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One request counted in `waiting` while it lives.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(waiting: &'a AtomicUsize) -> Self {
        waiting.fetch_add(1, Ordering::SeqCst);
        Waiting(waiting)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Locks the core for a request; while it waits, `waiting` is raised so that a tick at a yield point lets it in.
fn lock_core<'a>(core: &'a Mutex<Core>, waiting: &AtomicUsize) -> io::Result<MutexGuard<'a, Core>> {
    #[cfg(test)]
    CORE_LOCKS.with(|n| n.set(n.get() + 1));
    let _waiting = Waiting::new(waiting);
    core.lock().map_err(busy)
}

/// The core as a tick holds it: locked, and let go at the yield points of the tick (R-125).
pub struct Held<'a> {
    mutex: &'a Mutex<Core>,
    guard: Option<MutexGuard<'a, Core>>,
    waiting: &'a AtomicUsize,
}

impl Held<'_> {
    /// Lets the requests that wait for the core run, then takes it again: at once if none waits. The lock is not fair,
    /// and a client locks it once for each of its lines, so after a request waited the counter of waiting requests must
    /// stay zero for `QUIET`; the whole wait is at most 2 s so that a stuck client cannot stop the tick.
    pub fn yield_to_requests(&mut self) {
        self.guard = None;
        let start = Instant::now();
        if self.waiting.load(Ordering::SeqCst) > 0 {
            let mut quiet_since = None;
            while start.elapsed() < Duration::from_secs(2) {
                if self.waiting.load(Ordering::SeqCst) > 0 {
                    quiet_since = None;
                } else if quiet_since.get_or_insert_with(Instant::now).elapsed() >= QUIET {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.guard = Some(self.mutex.lock().unwrap_or_else(|e| e.into_inner()));
    }
}

impl Deref for Held<'_> {
    type Target = Core;
    fn deref(&self) -> &Core {
        // The guard is only absent inside `yield_to_requests`, which holds `&mut self`.
        self.guard.as_deref().unwrap_or_else(|| std::process::abort())
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Core {
        self.guard.as_deref_mut().unwrap_or_else(|| std::process::abort())
    }
}

/// Calls `tick` at once and then every `every` until `stop` is set or the lock is poisoned; either way `stop` ends set.
fn run_ticks(
    core: &Mutex<Core>,
    waiting: &AtomicUsize,
    stop: &AtomicBool,
    every: Duration,
    mut tick: impl FnMut(&mut Held),
) {
    let _stop_on_exit = StopOnDrop(stop);
    while !stop.load(Ordering::Relaxed) {
        let Ok(guard) = core.lock() else { return };
        let mut locked = Held {
            mutex: core,
            guard: Some(guard),
            waiting,
        };
        {
            let _turn = turnmark::turn("tick");
            tick(&mut locked);
            if let Some(last) = locked.events_after(0).last() {
                turnmark::Marker::global().note_journal(last.event().seq, Instant::now());
            }
        }
        drop(locked);
        let rest = Instant::now();
        while !stop.load(Ordering::Relaxed) && rest.elapsed() < every {
            std::thread::sleep(POLL.min(every.saturating_sub(rest.elapsed())));
        }
    }
}

/// Serves the core on a local socket until `stop` is set, then records `core_stopped` and removes the socket.
/// A stale socket file is replaced; one a live core answers on is `AddrInUse`.
pub fn serve(core: Core, socket: &Path, stop: Arc<AtomicBool>) -> io::Result<()> {
    serve_ticking(core, socket, stop, Duration::MAX, |_| {})
}

/// Like `serve`; once the socket is bound it also calls `tick` at once and then every `every`, with or without clients
/// (R-010). The core is locked only during a call, and subscribers get the events a call records.
pub fn serve_ticking(
    core: Core,
    socket: &Path,
    stop: Arc<AtomicBool>,
    every: Duration,
    tick: impl FnMut(&mut Held) + Send,
) -> io::Result<()> {
    serve_pages(core, socket, stop, every, tick, Box::new(NoPages))
}

/// Like `serve_ticking`, with `pages` answering the page queries and owner actions of the clients (R-125).
pub fn serve_pages(
    core: Core,
    socket: &Path,
    stop: Arc<AtomicBool>,
    every: Duration,
    tick: impl FnMut(&mut Held) + Send,
    pages: Box<dyn Pages>,
) -> io::Result<()> {
    // Not `Path::exists`: on Windows it can fail for a socket file.
    match channel::is_socket(socket) {
        Ok(false) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "not a socket file")),
        Ok(true) if UnixStream::connect(socket).is_ok() => return Err(io::ErrorKind::AddrInUse.into()),
        Ok(true) => channel::remove(socket)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(socket)?;
    if let Err(e) = channel::owner_only(socket) {
        // The first error is the one to report.
        drop(channel::remove(socket));
        return Err(e);
    }
    listener.set_nonblocking(true)?;
    turnmark::start_watchdog();
    let (core, pages, stop) = (Mutex::new(core), Mutex::new(pages), &*stop);
    let waiting = AtomicUsize::new(0);
    let mut result = Ok(());
    std::thread::scope(|scope| {
        let ticked = &core;
        let waiting = &waiting;
        scope.spawn(move || run_ticks(ticked, waiting, stop, every, tick));
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let (core, pages, waiting) = (&core, &pages, waiting);
                    scope.spawn(move || drop(serve_client(core, pages, waiting, stream, socket, stop)));
                }
                Err(e) if timed_out(&e) || transient_accept(&e) => std::thread::sleep(POLL),
                Err(e) => {
                    result = Err(e);
                    stop.store(true, Ordering::Relaxed);
                }
            }
        }
    });
    let stopped = core
        .into_inner()
        .map_err(busy)
        .and_then(|mut c| c.record(core_stopped_cleanly()).map(drop).map_err(busy));
    drop(channel::remove(socket));
    result.and(stopped)
}

/// Sends `hello` and then `line` to the core on `socket`; returns every reply line until the core closes.
pub fn request(socket: &Path, line: &str, timeout: Duration) -> io::Result<Vec<String>> {
    let mut stream = channel::connect(socket)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    // One write: the server must not see the hello line and wait for the request line (R-125).
    let text = format!("{{\"type\":\"hello\",\"version\":{PROTOCOL_VERSION}}}\n{line}\n");
    stream.write_all(text.as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    BufReader::new(stream).lines().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TmpDir;
    use crate::failures::guard_crashed;
    use crate::pages::{ActLater, Later, Refusal};
    use crate::protocol::{Request, Response};
    use kapel_link::{Action, Done, Page, Query};
    use std::sync::mpsc::{Receiver, Sender, channel as queue};
    use std::thread::JoinHandle;

    type R = Result<(), Box<dyn std::error::Error>>;
    const STATE: &str = "{\"type\":\"state\"}";
    /// A guard against a hang, not a speed limit: on a busy disk the journal syncs can take seconds.
    const WAIT: Duration = Duration::from_secs(60);

    struct Live(TmpDir, std::path::PathBuf, Arc<AtomicBool>, JoinHandle<io::Result<()>>);

    /// Starts a server on a journal that holds unit U-1.
    fn start(name: &str) -> Result<Live, Box<dyn std::error::Error>> {
        let live = start_with(name, serve)?;
        // The socket file is there before the socket listens.
        let started = Instant::now();
        while channel::connect(&live.1).is_err() && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(live)
    }

    fn start_with(
        name: &str,
        run: impl FnOnce(Core, &Path, Arc<AtomicBool>) -> io::Result<()> + Send + 'static,
    ) -> Result<Live, Box<dyn std::error::Error>> {
        let dir = TmpDir::new("server", name)?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        let unit = serde_json::json!({"seq": 1, "kind": "status", "project": "kapel", "who": {"role": "program"},
            "unit": "U-1", "data": {"status": "running"}});
        core.append(serde_json::from_value(unit)?)?;
        let (socket, stop) = (dir.join("s.sock"), Arc::new(AtomicBool::new(false)));
        let (s, t) = (socket.clone(), stop.clone());
        let handle = std::thread::spawn(move || run(core, &s, t));
        let started = Instant::now();
        while !channel::is_socket(&socket).unwrap_or(false) && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(Live(dir, socket, stop, handle))
    }

    fn finish(live: Live) -> R {
        live.2.store(true, Ordering::Relaxed);
        let started = Instant::now();
        while !live.3.is_finished() && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        let waited = started.elapsed();
        assert!(live.3.is_finished(), "stop did not end the server, waited {waited:?}");
        live.3.join().map_err(|_| "server panicked")??;
        let left = channel::is_socket(&live.1).map_err(|e| e.kind());
        assert_eq!(left, Err(io::ErrorKind::NotFound));
        drop(live.0);
        Ok(())
    }

    /// Starts a server whose tick records an event and sends its seq.
    fn start_recording(name: &str, every: Duration) -> Result<(Live, Receiver<u64>), Box<dyn std::error::Error>> {
        let (sent, seqs) = queue();
        let tick = move |core: &mut Held| {
            if let Ok(rec) = core.record(guard_crashed("tick", None)) {
                // The test may have stopped listening.
                sent.send(rec.event().seq).ok();
            }
        };
        let live = start_with(name, move |c, s, t| serve_ticking(c, s, t, every, tick))?;
        Ok((live, seqs))
    }

    /// Connects, subscribes after `from_seq` and returns the seqs of the next `count` events; then disconnects.
    fn read_events(socket: &Path, from_seq: u64, count: usize) -> Result<Vec<u64>, Box<dyn std::error::Error>> {
        let mut client = channel::connect(socket)?;
        client.set_read_timeout(Some(WAIT))?;
        writeln!(client, "{{\"type\":\"hello\",\"version\":{PROTOCOL_VERSION}}}")?;
        writeln!(client, "{{\"type\":\"subscribe\",\"from_seq\":{from_seq}}}")?;
        let mut seqs = Vec::new();
        for line in BufReader::new(client).lines().skip(1).take(count) {
            let event: serde_json::Value = serde_json::from_str(&line?)?;
            seqs.push(event["seq"].as_u64().ok_or("not an event")?);
        }
        Ok(seqs)
    }

    #[test]
    fn tick_records_repeatedly_with_no_client() -> R {
        let (live, seqs) = start_recording("alone", Duration::from_millis(30))?;
        let first = seqs.recv_timeout(WAIT)?;
        assert_eq!(seqs.recv_timeout(WAIT)?, first + 1);
        assert_eq!(seqs.recv_timeout(WAIT)?, first + 2);
        finish(live)
    }

    #[test]
    fn a_returning_client_sees_events_recorded_while_away() -> R {
        let (live, seqs) = start_recording("away", Duration::from_millis(30))?;
        seqs.recv_timeout(WAIT)?;
        seqs.recv_timeout(WAIT)?;
        let seen = read_events(&live.1, 0, 3)?;
        assert_eq!(seen, [1, 2, 3]);
        // Everything queued so far may predate the disconnect; the two after it do not.
        while seqs.try_recv().is_ok() {}
        seqs.recv_timeout(WAIT)?;
        let away = seqs.recv_timeout(WAIT)?;
        let later = read_events(&live.1, 3, usize::try_from(away - 3)?)?;
        assert_eq!(later, (4..=away).collect::<Vec<_>>());
        finish(live)
    }

    #[test]
    fn stop_ends_a_server_with_an_hour_period_quickly() -> R {
        let (live, seqs) = start_recording("hour", Duration::from_secs(3600))?;
        seqs.recv_timeout(WAIT)?;
        assert!(seqs.recv_timeout(Duration::from_millis(100)).is_err());
        finish(live)
    }

    #[test]
    fn parts_are_balanced_after_a_request() -> R {
        // The marker is shared by every server of this process: only this thread's parts are this test's.
        let marker = turnmark::Marker::global();
        let served = serve_here("parts")?;
        assert_eq!(marker.stand_here(), []);
        let (stop, mut ticked) = (AtomicBool::new(false), false);
        run_ticks(&served.core, &AtomicUsize::new(0), &stop, Duration::ZERO, |_| {
            ticked = !marker.stand_here().is_empty();
            stop.store(true, Ordering::Relaxed);
        });
        assert!(ticked);
        assert_eq!(marker.stand_here(), []);
        Ok(())
    }

    #[test]
    fn a_refused_serve_never_ticks() -> R {
        let dir = TmpDir::new("server", "noticks")?;
        let file = dir.join("not-a-socket");
        std::fs::write(&file, "data")?;
        let mut ticks = 0;
        let core = Core::open(&dir.join("a.jsonl"))?;
        let stop = Arc::new(AtomicBool::new(false));
        assert!(serve_ticking(core, &file, stop, Duration::ZERO, |_| ticks += 1).is_err());
        assert_eq!(ticks, 0);
        Ok(())
    }

    #[test]
    fn only_errors_of_one_connection_or_call_are_transient_for_accept() {
        use io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted, Other, PermissionDenied};
        for kind in [ConnectionAborted, ConnectionReset, Interrupted] {
            assert!(transient_accept(&kind.into()), "{kind:?}");
        }
        for kind in [PermissionDenied, Other] {
            assert!(!transient_accept(&kind.into()), "{kind:?}");
        }
    }

    #[test]
    fn answers_hello_and_state_and_stops_cleanly() -> R {
        let live = start("state")?;
        let lines = request(&live.1, STATE, WAIT)?;
        assert!(lines[0].contains("\"hello\"") && lines[1].contains("U-1"), "{lines:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&live.1)?.permissions().mode() & 0o777, 0o600);
        }
        finish(live)
    }

    #[test]
    fn stop_command_is_acked_and_stops_the_server_cleanly() -> R {
        let live = start("stopcommand")?;
        let lines = request(&live.1, "{\"type\":\"command\",\"command\":\"stop\",\"args\":{}}", WAIT)?;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].contains("\"hello\"") && lines[1].contains("\"ack\""),
            "{lines:?}"
        );
        let started = Instant::now();
        while !live.3.is_finished() && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        let waited = started.elapsed();
        assert!(
            live.3.is_finished(),
            "the stop command did not end the server, waited {waited:?}"
        );
        let left = channel::is_socket(&live.1).map_err(|e| e.kind());
        assert_eq!(left, Err(io::ErrorKind::NotFound));
        let journal = Core::open_quiet(&live.0.join("j.jsonl"))?;
        let events = journal.events_after(0);
        let kinds: Vec<_> = events.iter().map(|r| r.event().kind.as_str()).collect();
        assert!(kinds.ends_with(&["owner_command", "core_stopped"]), "{kinds:?}");
        finish(live)
    }

    #[test]
    fn another_command_leaves_the_server_running() -> R {
        let live = start("pause")?;
        let pause = "{\"type\":\"command\",\"command\":\"pause\",\"args\":{}}";
        assert!(request(&live.1, pause, WAIT)?[1].contains("\"ack\""));
        std::thread::sleep(POLL * 5);
        assert!(!live.2.load(Ordering::Relaxed));
        assert_eq!(request(&live.1, STATE, WAIT)?.len(), 2);
        finish(live)
    }

    #[test]
    fn command_is_acked_and_reaches_a_subscriber() -> R {
        let live = start("command")?;
        let mut sub = channel::connect(&live.1)?;
        sub.set_read_timeout(Some(WAIT))?;
        writeln!(sub, "{{\"type\":\"hello\",\"version\":1}}\n{{\"type\":\"subscribe\"}}")?;
        let mut reader = BufReader::new(sub);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        let sent = "{\"type\":\"command\",\"command\":\"pause\",\"args\":{}}";
        assert!(request(&live.1, sent, WAIT)?[1].contains("\"ack\""));
        let mut event = String::new();
        let started = Instant::now();
        while !event.contains("owner_command") {
            event.clear();
            assert!(
                reader.read_line(&mut event)? > 0 && started.elapsed() < WAIT,
                "no event"
            );
        }
        finish(live)
    }

    struct Served {
        core: Mutex<Core>,
        lines: Vec<String>,
    }

    /// Serves one client, which sends a `state` request, on the calling thread.
    fn serve_here(name: &str) -> Result<Served, Box<dyn std::error::Error>> {
        let dir = TmpDir::new("server", name)?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        let unit = serde_json::json!({"seq": 1, "kind": "status", "project": "kapel", "who": {"role": "program"},
            "unit": "U-1", "data": {"status": "running"}});
        core.append(serde_json::from_value(unit)?)?;
        let socket = dir.join("s.sock");
        let listener = UnixListener::bind(&socket)?;
        channel::owner_only(&socket)?;
        let mut client = channel::connect(&socket)?;
        client.set_read_timeout(Some(WAIT))?;
        writeln!(client, "{{\"type\":\"hello\",\"version\":{PROTOCOL_VERSION}}}\n{STATE}")?;
        client.shutdown(std::net::Shutdown::Write)?;
        let (stream, _) = listener.accept()?;
        let (core, pages) = (Mutex::new(core), Mutex::new(Box::new(NoPages) as Box<dyn Pages>));
        let (waiting, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
        serve_client(&core, &pages, &waiting, stream, &socket, &stop)?;
        let lines = BufReader::new(client).lines().collect::<io::Result<Vec<_>>>()?;
        Ok(Served { core, lines })
    }

    /// A request line waits for a long tick once: it takes the core lock once, for its answer and its events.
    #[test]
    fn a_request_waits_for_a_long_tick_once() -> R {
        let before = CORE_LOCKS.get();
        let lines = serve_here("waits")?.lines;
        let locks = CORE_LOCKS.get() - before;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("U-1"), "{lines:?}");
        assert_eq!(locks, 2);
        Ok(())
    }

    #[test]
    fn a_subscriber_gets_its_command_event_after_the_ack_in_one_batch() -> R {
        let live = start("batch")?;
        let sent = "{\"type\":\"command\",\"command\":\"pause\",\"args\":{}}";
        let lines = request(&live.1, &format!("{{\"type\":\"subscribe\"}}\n{sent}"), WAIT)?;
        let at = |needle: &str| lines.iter().position(|l| l.contains(needle));
        assert!(at("\"ack\"") < at("owner_command"), "{lines:?}");
        assert!(at("owner_command").is_some(), "{lines:?}");
        finish(live)
    }

    #[test]
    fn stale_socket_is_replaced_and_live_one_is_kept() -> R {
        let dir = TmpDir::new("server", "stale")?;
        let socket = dir.join("s.sock");
        drop(UnixListener::bind(&socket)?);
        let stop = Arc::new(AtomicBool::new(true));
        serve(Core::open(&dir.join("a.jsonl"))?, &socket, stop.clone())?;
        let live = start("live")?;
        let err = serve(Core::open(&dir.join("b.jsonl"))?, &live.1, stop)
            .err()
            .map(|e| e.kind());
        assert_eq!(err, Some(io::ErrorKind::AddrInUse));
        finish(live)
    }

    #[test]
    fn a_regular_file_is_never_removed() -> R {
        let dir = TmpDir::new("server", "file")?;
        let file = dir.join("j.jsonl");
        std::fs::write(&file, "data")?;
        assert!(
            serve(
                Core::open(&dir.join("a.jsonl"))?,
                &file,
                Arc::new(AtomicBool::new(true))
            )
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(&file)?, "data");
        Ok(())
    }

    #[test]
    fn two_clients_at_once_both_get_answers() -> R {
        let live = start("two")?;
        let a = channel::connect(&live.1)?;
        let other = std::thread::spawn({
            let socket = live.1.clone();
            move || request(&socket, STATE, WAIT)
        });
        assert_eq!(request(&live.1, STATE, WAIT)?.len(), 2);
        assert_eq!(other.join().map_err(|_| "client panicked")??.len(), 2);
        drop(a);
        finish(live)
    }

    #[test]
    fn an_idle_client_stays_connected_and_a_split_line_arrives_whole() -> R {
        let live = start("idle")?;
        let mut client = channel::connect(&live.1)?;
        client.set_read_timeout(Some(WAIT))?;
        std::thread::sleep(Duration::from_millis(500));
        let (head, tail) = STATE.split_at(STATE.len() / 2);
        write!(client, "{{\"type\":\"hello\",\"version\":{PROTOCOL_VERSION}}}\n{head}")?;
        std::thread::sleep(Duration::from_millis(100));
        writeln!(client, "{tail}")?;
        client.shutdown(std::net::Shutdown::Write)?;
        let lines = BufReader::new(client).lines().collect::<io::Result<Vec<_>>>()?;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("\"hello\"") && lines[1].contains("U-1"), "{lines:?}");
        finish(live)
    }

    #[test]
    fn eight_clients_at_once_all_get_answers() -> R {
        let live = start("eight")?;
        let clients: Vec<_> = (0..8)
            .map(|_| {
                let socket = live.1.clone();
                std::thread::spawn(move || request(&socket, STATE, WAIT))
            })
            .collect();
        for client in clients {
            assert_eq!(client.join().map_err(|_| "client panicked")??.len(), 2);
        }
        finish(live)
    }

    /// Its projects page and its actions are slow: the first of them reports that it runs and waits for the release.
    /// Other pages are answered at once.
    struct Slow(Sender<()>, Option<Receiver<()>>);

    impl Slow {
        fn waiting(&mut self) -> Option<impl FnOnce() -> Result<(), Refusal> + Send + use<>> {
            let (running, release) = (self.0.clone(), self.1.take()?);
            Some(move || {
                let failed = |e: &dyn std::fmt::Display| Refusal::Refused(e.to_string());
                running.send(()).map_err(|e| failed(&e))?;
                release.recv_timeout(WAIT).map_err(|e| failed(&e))
            })
        }
    }

    impl Pages for Slow {
        fn page(&mut self, _core: &mut Core, _query: &Query) -> Result<Page, Refusal> {
            Ok(Page::Sessions(Vec::new()))
        }

        fn act(&mut self, _core: &mut Core, _action: &Action) -> Result<Done, Refusal> {
            Err(Refusal::Refused("no".to_string()))
        }

        fn page_later(&mut self, _core: &mut Core, query: &Query) -> Option<Later> {
            if *query != Query::Projects {
                return None;
            }
            let wait = self.waiting()?;
            Some(Box::new(move || wait().map(|()| Page::Projects(Vec::new()))))
        }

        fn act_later(&mut self, _core: &mut Core, _action: &Action) -> Option<ActLater> {
            let wait = self.waiting()?;
            Some(Box::new(move || {
                let waited = wait();
                Box::new(move |core: &mut Core| {
                    waited?;
                    let recorded = core.record(guard_crashed("finish", None));
                    let recorded = recorded.map_err(|e| Refusal::Refused(e.to_string()))?;
                    Ok(Done {
                        seq: Some(recorded.event().seq),
                    })
                })
            }))
        }
    }

    /// While `slow` waits on a `Slow` hook, ticks run and other clients are answered; returns its reply after the release.
    fn served_beside(name: &str, slow: &Request) -> Result<String, Box<dyn std::error::Error>> {
        let ((running, runs), (release, released)) = (queue(), queue());
        let (sent, ticks) = queue();
        let tick = move |_: &mut Held| {
            // The test may have stopped listening.
            sent.send(()).ok();
        };
        let pages = Box::new(Slow(running, Some(released)));
        let every = Duration::from_millis(30);
        let live = start_with(name, move |c, s, t| serve_pages(c, s, t, every, tick, pages))?;
        let slow = serde_json::to_string(slow)?;
        let other = serde_json::to_string(&Request::Page { query: Query::Sessions })?;
        let socket = live.1.clone();
        let slow = std::thread::spawn(move || request(&socket, &slow, WAIT));
        runs.recv_timeout(WAIT)?;
        while ticks.try_recv().is_ok() {}
        ticks.recv_timeout(WAIT)?;
        ticks.recv_timeout(WAIT)?;
        assert!(request(&live.1, STATE, WAIT)?[1].contains("U-1"));
        assert!(request(&live.1, &other, WAIT)?[1].contains("\"sessions\""));
        assert!(!slow.is_finished());
        release.send(())?;
        let lines = slow.join().map_err(|_| "client panicked")??;
        assert_eq!(lines.len(), 2, "{lines:?}");
        finish(live)?;
        Ok(lines[1].clone())
    }

    /// Its pages note how many requests are counted as waiting while each is answered.
    struct Counting(Arc<AtomicUsize>, Arc<Mutex<Vec<usize>>>);

    impl Pages for Counting {
        fn page(&mut self, _core: &mut Core, _query: &Query) -> Result<Page, Refusal> {
            if let Ok(mut seen) = self.1.lock() {
                seen.push(self.0.load(Ordering::SeqCst));
            }
            Ok(Page::Sessions(Vec::new()))
        }

        fn act(&mut self, _core: &mut Core, _action: &Action) -> Result<Done, Refusal> {
            Err(Refusal::Refused("no".to_string()))
        }
    }

    #[test]
    fn a_received_line_counts_as_waiting_until_it_is_answered() -> R {
        let dir = TmpDir::new("server", "queued")?;
        let socket = dir.join("s.sock");
        let listener = UnixListener::bind(&socket)?;
        channel::owner_only(&socket)?;
        let mut client = channel::connect(&socket)?;
        let page = serde_json::to_string(&Request::Page { query: Query::Sessions })?;
        let text = format!("{{\"type\":\"hello\",\"version\":{PROTOCOL_VERSION}}}\n{page}\n{page}\n");
        client.write_all(text.as_bytes())?;
        client.shutdown(std::net::Shutdown::Write)?;
        let (stream, _) = listener.accept()?;
        let (waiting, seen) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(Vec::new())));
        let counting = Box::new(Counting(waiting.clone(), seen.clone())) as Box<dyn Pages>;
        let core = Mutex::new(Core::open_quiet(&dir.join("j.jsonl"))?);
        serve_client(
            &core,
            &Mutex::new(counting),
            &waiting,
            stream,
            &socket,
            &AtomicBool::new(false),
        )?;
        assert_eq!(*seen.lock().map_err(|_| "poisoned")?, [1, 0]);
        assert_eq!(waiting.load(Ordering::SeqCst), 0);
        Ok(())
    }

    /// Starts a server whose tick is two parts of 400 ms, with a yield between them if `yields` (then the first part
    /// ends when a request waits); returns the time a `state` request sent at the start of the tick takes.
    fn request_during_tick(name: &str, yields: bool) -> Result<Duration, Box<dyn std::error::Error>> {
        let (entered, in_tick) = queue();
        let (done, ended) = queue();
        let part = Duration::from_millis(400);
        let tick = move |held: &mut Held| {
            entered.send(()).ok();
            if yields {
                // The request is counted as waiting only after its connect and admit, which can be slow.
                let start = Instant::now();
                while held.waiting.load(Ordering::SeqCst) == 0 && start.elapsed() < WAIT {
                    std::thread::sleep(Duration::from_millis(1));
                }
                held.yield_to_requests();
            } else {
                std::thread::sleep(part);
            }
            std::thread::sleep(part);
            done.send(()).ok();
        };
        let live = start_with(name, move |c, s, t| serve_ticking(c, s, t, Duration::MAX, tick))?;
        in_tick.recv_timeout(WAIT)?;
        let sent = Instant::now();
        assert!(request(&live.1, STATE, WAIT)?[1].contains("U-1"));
        let took = sent.elapsed();
        if yields {
            // The tick signals its end before it lets go of the core: an answer after that was not let in.
            assert!(ended.try_recv().is_err(), "answered only after the tick ended");
        }
        ended.recv_timeout(WAIT)?;
        finish(live)?;
        Ok(took)
    }

    #[test]
    fn a_request_is_answered_between_the_parts_of_a_tick() -> R {
        let took = request_during_tick("yields", true)?;
        assert!(took < Duration::from_millis(500), "{took:?}");
        Ok(())
    }

    #[test]
    fn a_yield_that_found_a_request_waiting_returns_only_after_a_quiet_window() -> R {
        let dir = TmpDir::new("server", "quiet")?;
        let core = Mutex::new(Core::open_quiet(&dir.join("j.jsonl"))?);
        let waiting = AtomicUsize::new(1);
        let mut held = Held {
            mutex: &core,
            guard: Some(core.lock().map_err(|_| "poisoned")?),
            waiting: &waiting,
        };
        let (zeroed, back) = std::thread::scope(|scope| {
            let request = scope.spawn(|| {
                // Locked only once the yield has let the core go; the sleep lets it see the waiting request.
                drop(core.lock());
                std::thread::sleep(Duration::from_millis(100));
                let zeroed = Instant::now();
                waiting.store(0, Ordering::SeqCst);
                zeroed
            });
            held.yield_to_requests();
            (request.join(), Instant::now())
        });
        let quiet = back.duration_since(zeroed.map_err(|_| "request panicked")?);
        assert!(quiet >= QUIET, "{quiet:?}");
        Ok(())
    }

    #[test]
    fn a_tick_that_never_yields_runs_to_the_end() -> R {
        let took = request_during_tick("noyield", false)?;
        assert!(took >= Duration::from_millis(500), "{took:?}");
        Ok(())
    }

    #[test]
    fn a_slow_page_holds_neither_the_ticks_nor_other_clients() -> R {
        let reply = served_beside("slow", &Request::Page { query: Query::Projects })?;
        assert!(reply.contains("\"projects\""), "{reply}");
        Ok(())
    }

    #[test]
    fn a_slow_action_holds_neither_the_ticks_nor_other_clients() -> R {
        let action = Action::ArchiveProject { project: "p".into() };
        let reply = served_beside("slowact", &Request::Act { action })?;
        assert_eq!(reply, encode_line(&Response::Done { seq: Some(2) })?.trim_end());
        Ok(())
    }
}
