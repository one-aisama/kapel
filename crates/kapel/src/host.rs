//! The session host: one thread runs every hosted session for the synchronous build loop (R-005, R-010).
//!
//! The build loop is synchronous under the core lock and a session is async, so one thread
//! owns a current-thread tokio runtime and every session.

pub use crate::sessiontask::{HostEvent, Launching, Seen, Tag};

use crate::sessiontask::{Command, Reply, run};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError, mpsc};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const ENDED: &str = "the session host thread has ended";

/// What the host thread is asked to do: start a session, or command the one with this number.
enum Order {
    Launch(Box<Launching>, Reply),
    To(String, Command),
}

/// The command senders of the hosted sessions, by session number.
type Sessions = HashMap<String, UnboundedSender<Command>>;

/// Removes the ended sessions: a session task drops its command receiver when it ends.
fn drop_ended(sessions: &mut Sessions) {
    sessions.retain(|_, commands| !commands.is_closed());
}

/// The handle of the host thread. Dropping it ends the thread and kills every session.
pub struct Host {
    orders: UnboundedSender<Order>,
    events: Mutex<mpsc::Receiver<HostEvent>>,
}

impl Host {
    /// Starts the host thread.
    pub fn new() -> Result<Host, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("the session host runtime: {e}"))?;
        let (orders, received) = unbounded_channel();
        let (seen, events) = mpsc::channel();
        std::thread::Builder::new()
            .name("session-host".into())
            .spawn(move || runtime.block_on(serve(received, seen)))
            .map_err(|e| format!("the session host thread: {e}"))?;
        Ok(Host {
            orders,
            events: Mutex::new(events),
        })
    }

    /// Starts a session; blocks until its process runs and has the first prompt, or failed to.
    pub fn launch(&self, l: Launching) -> Result<(), String> {
        let (reply, answer) = mpsc::channel();
        let order = Order::Launch(Box::new(l), reply);
        self.orders.send(order).map_err(|_| ENDED.to_string())?;
        answer.recv().map_err(|_| ENDED.to_string())?
    }

    /// Sends a user message to a session; only between its turns (after a result line).
    pub fn send(&self, number: &str, text: &str) {
        self.order(number, Command::Send(text.into()));
    }

    /// Closes a session; its Closed event follows.
    pub fn close(&self, number: &str) {
        self.order(number, Command::Close);
    }

    /// The events that arrived since the last call; does not block.
    pub fn drain(&self) -> Vec<HostEvent> {
        // A receiver stays usable whatever a panicking holder of the lock did.
        let events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        events.try_iter().collect()
    }

    fn order(&self, number: &str, command: Command) {
        // It fails only when the host thread has ended, and then there is no session to command.
        drop(self.orders.send(Order::To(number.into(), command)));
    }
}

/// Runs the orders until the Host is dropped; the runtime then drops every session task,
/// and a dropped session kills its process.
async fn serve(mut orders: UnboundedReceiver<Order>, seen: mpsc::Sender<HostEvent>) {
    let mut sessions = Sessions::new();
    while let Some(order) = orders.recv().await {
        drop_ended(&mut sessions);
        match order {
            Order::Launch(l, reply) => {
                let (commands, received) = unbounded_channel();
                sessions.insert(l.tag.record.number.clone(), commands);
                tokio::spawn(run(*l, reply, received, seen.clone()));
            }
            Order::To(number, command) => {
                if let Some(session) = sessions.get(&number) {
                    // A session that has ended takes no commands; its Closed event said so.
                    drop(session.send(command));
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::sessiontask::tests::launching;
    use kapel_claude::Incoming;
    use std::time::{Duration, Instant};

    /// Polls the host until it has shown `count` events of session 7.
    fn polled(host: &Host, count: usize) -> Vec<Seen> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while seen.len() < count && Instant::now() < deadline {
            for event in host.drain() {
                assert_eq!(event.tag.record.number, "7");
                seen.push(event.seen);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    fn answered(seen: &[Seen]) -> bool {
        matches!(seen, [Seen::Line(Incoming::Init { .. }), Seen::Line(Incoming::Result { text, .. })] if text == "done")
    }

    #[test]
    fn an_ended_session_leaves_the_map_and_a_live_one_stays() {
        let (ended, ended_commands) = unbounded_channel();
        let (live, _live_commands) = unbounded_channel();
        let mut sessions = Sessions::from([("7".into(), ended), ("8".into(), live)]);
        drop(ended_commands);
        drop_ended(&mut sessions);
        assert_eq!(sessions.keys().collect::<Vec<_>>(), ["8"]);
    }

    #[test]
    fn a_host_launches_sends_and_closes_a_session() -> Result<(), Box<dyn std::error::Error>> {
        fn shared<T: Send + Sync>() {}
        shared::<Host>();
        let host = Host::new()?;
        host.launch(launching("sh")?)?;
        assert!(answered(&polled(&host, 2)));
        host.send("7", "again");
        assert!(answered(&polled(&host, 2)));
        host.close("7");
        assert!(matches!(polled(&host, 1).as_slice(), [Seen::Closed(None)]));
        assert!(host.launch(launching("no-such-program")?).is_err());
        Ok(())
    }
}
