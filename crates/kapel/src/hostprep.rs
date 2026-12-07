//! A session prepared off the turn before its start, one preparation per device at a time (R-010).

use crate::sessiontask::{Asked, Command, HostEvent, Launching, Seen, run};
use std::sync::{Arc, mpsc};
use tokio::sync::{Mutex, mpsc::UnboundedReceiver};

/// The blocking job that prepares a session; it gives the program and arguments to start.
pub type Prepare = Box<dyn FnOnce() -> Result<(String, Vec<String>), String> + Send>;

/// The life of a prepared session: its preparation, then the life of a launched one. Every end,
/// a failure before the start included, is a Closed event.
pub(crate) async fn run_prepared(
    mut l: Launching,
    device: Arc<Mutex<()>>,
    prepare: Prepare,
    mut commands: UnboundedReceiver<Command>,
    seen: mpsc::Sender<HostEvent>,
    asked: Asked,
) {
    let tag = l.tag.clone();
    let closed = |error| {
        drop(seen.send(HostEvent {
            tag,
            seen: Seen::Closed(error),
        }));
    };
    let job = async {
        let held = device.lock_owned().await;
        // The job holds the lock itself: a close ends the wait for it, not the job.
        let job = tokio::task::spawn_blocking(move || {
            let _held = held;
            prepare()
        });
        job.await.map_err(|e| format!("the preparation of the session: {e}"))?
    };
    tokio::pin!(job);
    let prepared = loop {
        tokio::select! {
            // A close that is already there wins over a finished preparation.
            biased;
            command = commands.recv() => match command {
                Some(Command::Close) | None => return closed(None),
                // There is no session yet to take it; a dropped reply tells its sender so.
                Some(Command::Send(_) | Command::Answer(..)) => {}
                Some(Command::Say(_, reply) | Command::Interrupt(reply)) => {
                    let why = format!("session {} has not started yet", l.tag.record.number);
                    drop(reply.send(Err(why)));
                }
            },
            prepared = &mut job => break prepared,
        }
    };
    match prepared {
        Ok((program, args)) => (l.program, l.args) = (program, args),
        Err(e) => return closed(Some(e)),
    }
    let (reply, answer) = mpsc::channel();
    run(l, reply, commands, seen.clone(), asked).await;
    // A failed start is only replied, with no event; a started session has shown its own end.
    if let Ok(Err(e)) = answer.try_recv() {
        closed(Some(e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{host::Host, sessiontask::tests::launching};
    use std::time::{Duration, Instant};

    const LIMIT: Duration = Duration::from_secs(10);

    /// Launches session `number` on `device`; its job reports that it runs, waits for the gate
    /// and then gives `outcome`, or the stand-in if that is None.
    fn prepared(
        host: &Host,
        number: &str,
        device: &str,
        outcome: Option<Result<(String, Vec<String>), String>>,
    ) -> Result<(mpsc::Receiver<()>, mpsc::Sender<()>), Box<dyn std::error::Error>> {
        let mut l = launching("sh")?;
        l.tag.record.number = number.into();
        let stand_in = (std::mem::take(&mut l.program), std::mem::take(&mut l.args));
        let (running, runs) = mpsc::channel();
        let (gate, opened) = mpsc::channel();
        let job: Prepare = Box::new(move || {
            let _ = running.send(());
            opened.recv_timeout(LIMIT).map_err(|e| e.to_string())?;
            outcome.unwrap_or(Ok(stand_in))
        });
        host.launch_prepared(l, device, job)?;
        Ok((runs, gate))
    }

    /// Polls the host until it has shown `count` events.
    fn polled(host: &Host, count: usize) -> Vec<(String, Seen)> {
        let deadline = Instant::now() + LIMIT;
        let mut seen = Vec::new();
        while seen.len() < count && Instant::now() < deadline {
            seen.extend(host.drain().into_iter().map(|e| (e.tag.record.number, e.seen)));
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    fn closed(host: &Host, number: &str) -> bool {
        matches!(polled(host, 1).as_slice(), [(n, Seen::Closed(None))] if n == number)
    }

    #[test]
    fn a_prepared_session_starts_what_the_job_gave() -> Result<(), Box<dyn std::error::Error>> {
        let host = Host::new()?;
        let (_runs, gate) = prepared(&host, "7", "a", None)?;
        gate.send(())?;
        let seen = polled(&host, 2);
        assert!(matches!(seen.as_slice(), [(_, Seen::Line(_)), (_, Seen::Line(_))]));
        Ok(())
    }

    #[test]
    fn a_device_prepares_one_at_a_time_and_a_close_starts_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let host = Host::new()?;
        let (first_runs, first_gate) = prepared(&host, "7", "a", None)?;
        first_runs.recv_timeout(LIMIT)?;
        let (waiting_runs, _waiting_gate) = prepared(&host, "8", "a", None)?;
        let (other_runs, _other_gate) = prepared(&host, "9", "b", None)?;
        other_runs.recv_timeout(LIMIT)?;
        host.close("8");
        assert!(closed(&host, "8"));
        host.close("7");
        assert!(closed(&host, "7"));
        // The closed session's job still runs and holds its device.
        let (next_runs, _next_gate) = prepared(&host, "10", "a", None)?;
        assert!(next_runs.recv_timeout(Duration::from_millis(200)).is_err());
        first_gate.send(())?;
        next_runs.recv_timeout(LIMIT)?;
        // The job that waited was dropped without a run.
        assert_eq!(
            waiting_runs.recv_timeout(LIMIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(host.drain().is_empty());
        Ok(())
    }

    #[test]
    fn a_failed_preparation_or_start_closes_with_the_reason() -> Result<(), Box<dyn std::error::Error>> {
        let host = Host::new()?;
        let failed = Err("no checkout".to_string());
        let missing = Ok(("no-such-program".to_string(), launching("sh")?.args));
        let unstarted = host.launch(launching("no-such-program")?).err().ok_or("it started")?;
        for (outcome, reason) in [(failed, "no checkout"), (missing, unstarted.as_str())] {
            let (_runs, gate) = prepared(&host, "7", "a", Some(outcome))?;
            gate.send(())?;
            let seen = polled(&host, 1);
            assert!(matches!(seen.as_slice(), [(_, Seen::Closed(Some(e)))] if e.contains(reason)));
        }
        host.launch_prepared(launching("sh")?, "a", Box::new(|| panic!("broken")))?;
        let seen = polled(&host, 1);
        assert!(matches!(seen.as_slice(), [(_, Seen::Closed(Some(e)))] if e.contains("panic")));
        Ok(())
    }
}
