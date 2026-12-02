//! Closing a client of the core stops nothing: the core keeps serving (R-010).

use kapel_core::channel;
use kapel_core::core::Core;
use kapel_core::protocol::{PROTOCOL_VERSION, Response, UnitView};
use kapel_core::server::{request, serve};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{JoinHandle, sleep};
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(10);
/// Many polls of the server: time for it to notice that a client is gone.
const SETTLE: Duration = Duration::from_millis(200);
const STATE: &str = "{\"type\":\"state\"}";

/// The temp folder of one test, removed on drop.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// A served core with two running units; `units` is what the first client saw.
struct Live {
    dir: Dir,
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    server: JoinHandle<io::Result<()>>,
    units: Vec<UnitView>,
}

fn start(name: &str) -> R<Live> {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-core-{}-{name}", std::process::id())));
    std::fs::create_dir_all(&dir.0)?;
    let mut core = Core::open(&dir.0.join("j.jsonl"))?;
    for unit in ["U-1", "U-2"] {
        let event = serde_json::json!({"seq": core.next_seq()?, "kind": "status", "project": "kapel",
            "who": {"role": "program"}, "unit": unit, "data": {"status": "running"}});
        core.append(serde_json::from_value(event)?)?;
    }
    let (socket, stop) = (dir.0.join("s.sock"), Arc::new(AtomicBool::new(false)));
    let (s, t) = (socket.clone(), stop.clone());
    let server = std::thread::spawn(move || serve(core, &s, t));
    let started = Instant::now();
    let units = loop {
        match units(&socket) {
            Ok(units) => break units,
            Err(e) if started.elapsed() > WAIT => return Err(e),
            Err(_) => sleep(Duration::from_millis(10)),
        }
    };
    assert_eq!(units.len(), 2);
    assert!(units.iter().all(|u| u.status == Some(kapel_model::UnitStatus::Running)));
    Ok(Live {
        dir,
        socket,
        stop,
        server,
        units,
    })
}

/// The units as a new client sees them.
fn units(socket: &Path) -> R<Vec<UnitView>> {
    let lines = request(socket, STATE, WAIT)?;
    match serde_json::from_str(lines.get(1).ok_or("no state reply")?)? {
        Response::State {
            units,
            journal_fault: None,
        } => Ok(units),
        other => Err(format!("{other:?}").into()),
    }
}

/// A client that has been greeted; `sent` goes out as it is right behind its `hello`.
fn client(socket: &Path, sent: &str) -> R<BufReader<channel::UnixStream>> {
    let mut stream = channel::connect(socket)?;
    stream.set_read_timeout(Some(WAIT))?;
    stream.set_write_timeout(Some(WAIT))?;
    write!(stream, "{{\"type\":\"hello\",\"version\":{PROTOCOL_VERSION}}}\n{sent}")?;
    let mut reader = BufReader::new(stream);
    match reply(&mut reader)? {
        Response::Hello { .. } => Ok(reader),
        other => Err(format!("{other:?}").into()),
    }
}

/// The next message of the core to this client.
fn reply(reader: &mut impl BufRead) -> R<Response> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

/// The seq of the next message, which must be an event.
fn event_seq(reader: &mut impl BufRead) -> R<u64> {
    match reply(reader)? {
        Response::Event { seq, .. } => Ok(seq),
        other => Err(format!("{other:?}").into()),
    }
}

/// Records one owner command through a client of its own; returns the seq the core acked.
fn command(socket: &Path) -> R<u64> {
    let pause = "{\"type\":\"command\",\"command\":\"pause\",\"args\":{}}";
    let lines = request(socket, pause, WAIT)?;
    match reply(&mut lines.get(1).ok_or("no command reply")?.as_bytes())? {
        Response::Ack { seq } => Ok(seq),
        other => Err(format!("{other:?}").into()),
    }
}

fn still_serving(live: &Live) -> R {
    sleep(SETTLE);
    assert!(!live.server.is_finished(), "the server ended");
    assert!(!live.stop.load(Ordering::Relaxed));
    assert_eq!(units(&live.socket)?, live.units);
    Ok(())
}

/// Stops the server; the journal then ends with its only `core_stopped`.
fn finish(live: Live) -> R {
    live.stop.store(true, Ordering::Relaxed);
    let started = Instant::now();
    while !live.server.is_finished() && started.elapsed() < WAIT {
        sleep(Duration::from_millis(10));
    }
    assert!(live.server.is_finished(), "stop did not end the server");
    live.server.join().map_err(|_| "server panicked")??;
    let events = kapel_journal::read_all(&live.dir.0.join("j.jsonl"))?.events;
    let stops = events.iter().filter(|r| r.event().kind == "core_stopped").count();
    assert_eq!(stops, 1);
    assert_eq!(events.last().map(|r| r.event().kind.as_str()), Some("core_stopped"));
    Ok(())
}

#[test]
fn a_client_dropped_before_hello_stops_nothing() -> R {
    let live = start("nohello")?;
    drop(channel::connect(&live.socket)?);
    still_serving(&live)?;
    finish(live)
}

#[test]
fn a_subscriber_dropped_without_goodbye_stops_nothing() -> R {
    let live = start("subscriber")?;
    let mut subscriber = client(&live.socket, "{\"type\":\"subscribe\",\"from_seq\":0}\n")?;
    // The whole history: the start of the core and the two units.
    for seq in 1..=3 {
        assert_eq!(event_seq(&mut subscriber)?, seq);
    }
    drop(subscriber);
    sleep(SETTLE);
    // A new event: the one the dropped subscriber was waiting for.
    assert_eq!(command(&live.socket)?, 4);
    still_serving(&live)?;
    finish(live)
}

#[test]
fn a_client_dropped_in_the_middle_of_a_line_stops_nothing() -> R {
    let live = start("midline")?;
    let half = client(&live.socket, &STATE[..STATE.len() / 2])?;
    // The server takes the half line in before the client is gone.
    sleep(SETTLE);
    drop(half);
    still_serving(&live)?;
    finish(live)
}

#[test]
fn a_dead_subscriber_with_unread_events_does_not_block_the_core() -> R {
    let live = start("unread")?;
    // From here on it reads nothing: the history and every later event stay unread.
    let subscriber = client(&live.socket, "{\"type\":\"subscribe\",\"from_seq\":0}\n")?;
    for seq in 4..=8 {
        assert_eq!(command(&live.socket)?, seq);
    }
    // The server sends them to the subscriber before it dies.
    sleep(SETTLE);
    drop(subscriber);
    for seq in 9..=13 {
        assert_eq!(command(&live.socket)?, seq);
    }
    still_serving(&live)?;
    finish(live)
}

#[test]
fn a_later_client_gets_every_event_recorded_while_no_client_was_there() -> R {
    let live = start("later")?;
    let mut first = client(&live.socket, "{\"type\":\"subscribe\",\"from_seq\":0}\n")?;
    for seq in 1..=3 {
        assert_eq!(event_seq(&mut first)?, seq);
    }
    drop(first);
    sleep(SETTLE);
    // No subscriber is there; each command's sender is gone as soon as it has its ack.
    for seq in 4..=8 {
        assert_eq!(command(&live.socket)?, seq);
    }
    let mut later = client(&live.socket, "{\"type\":\"subscribe\",\"from_seq\":3}\n")?;
    for seq in 4..=8 {
        assert_eq!(event_seq(&mut later)?, seq);
    }
    // The stream goes on from there: nothing twice, nothing skipped.
    assert_eq!(command(&live.socket)?, 9);
    assert_eq!(event_seq(&mut later)?, 9);
    drop(later);
    finish(live)
}
