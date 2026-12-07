//! The session host: one thread runs every hosted session for the synchronous build loop (R-005, R-010).
//!
//! The build loop is synchronous under the core lock and a session is async, so one thread
//! owns a current-thread tokio runtime and every session.

pub use crate::sessiontask::{HostEvent, Launching, Seen, Tag};

use crate::hostprep::{Prepare, run_prepared};
use crate::sessiontask::{Asked, Command, Reply, run};
use crate::transcript::Transcripts;
use kapel_link::{Ask, Conversation};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinSet;

const ENDED: &str = "the session host thread has ended";

/// The answers to questions that are not delivered, in the order they came (R-006).
#[derive(Default)]
struct Kept {
    /// Each with its session number and the request id of its question.
    waiting: Vec<(String, String, String)>,
    /// The dropped ones not reported yet: session number, request id of the question and why.
    dropped: Vec<(String, String, String)>,
}

/// Why a kept answer is dropped when its session no longer waits for its question.
const GONE: &str = "its question is no longer open";

/// The longest an ending host gives its sessions to close, before it drops their tasks.
const CLOSING: Duration = Duration::from_secs(5);
/// The longest it then waits for the running preparations.
const PREPARING: Duration = Duration::from_secs(1);
/// The longest the drop of a Host waits for its thread: a stuck task must not hang the stop of the core.
const JOINING: Duration = Duration::from_secs(10);

/// What the host thread is asked to do: start a session, prepare one on a device first,
/// or command the one with this number.
enum Order {
    Launch(Box<Launching>, Reply),
    Prepared(Box<Launching>, String, Prepare),
    To(String, Command),
}

/// The command senders of the hosted sessions, by session number.
type Sessions = HashMap<String, UnboundedSender<Command>>;

/// Removes the ended sessions: a session task drops its command receiver when it ends.
fn drop_ended(sessions: &mut Sessions) {
    sessions.retain(|_, commands| !commands.is_closed());
}

/// The handle of the host thread. Dropping it kills every session and waits for the thread to end (R-101).
pub struct Host {
    orders: UnboundedSender<Order>,
    /// None once the drop has taken it.
    thread: Option<JoinHandle<()>>,
    events: Mutex<mpsc::Receiver<HostEvent>>,
    asked: Asked,
    kept: Mutex<Kept>,
    /// The Claude Code config folders of this device, by connection name.
    connection_dirs: Mutex<HashMap<String, String>>,
}

impl Host {
    /// Starts the host thread.
    pub fn new() -> Result<Host, String> {
        Self::start(Asked::default())
    }

    /// Starts the host thread with conversations that are also kept in the folder, so a host over the same folder
    /// later shows them as closed (R-125).
    pub fn with_transcript_folder(folder: impl Into<PathBuf>) -> Result<Host, String> {
        Self::start(Asked::keeping(Transcripts::in_folder(folder)))
    }

    fn start(asked: Asked) -> Result<Host, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("the session host runtime: {e}"))?;
        let (orders, received) = unbounded_channel();
        let (seen, events) = mpsc::channel();
        let shared = asked.clone();
        let thread = std::thread::Builder::new()
            .name("session-host".into())
            .spawn(move || {
                runtime.block_on(serve(received, seen, shared));
                runtime.shutdown_timeout(PREPARING);
            })
            .map_err(|e| format!("the session host thread: {e}"))?;
        Ok(Host {
            orders,
            thread: Some(thread),
            events: Mutex::new(events),
            asked,
            kept: Mutex::default(),
            connection_dirs: Mutex::default(),
        })
    }

    /// Gives the host the config folder of each connection's login on this device (R-140).
    pub fn with_connection_dirs(self, dirs: HashMap<String, String>) -> Host {
        *self.connection_dirs.lock().unwrap_or_else(PoisonError::into_inner) = dirs;
        self
    }

    /// Sets the login folder of `connection` on a host that already serves; later sessions run under it.
    pub fn set_connection_dir(&self, connection: &str, dir: &str) {
        let mut dirs = self.connection_dirs.lock().unwrap_or_else(PoisonError::into_inner);
        dirs.insert(connection.to_string(), dir.to_string());
    }

    /// The config folder of the login of `connection`, a path on the device of that connection (R-140).
    pub fn connection_dir(&self, connection: Option<&str>) -> Option<String> {
        let dirs = self.connection_dirs.lock().unwrap_or_else(PoisonError::into_inner);
        dirs.get(connection?).cloned()
    }

    /// Runs a local session of a mapped connection under that login; over ssh the variable would not arrive,
    /// so a remote command sets it itself.
    fn log_in(&self, l: &mut Launching) {
        let Some(dir) = self.connection_dir(l.tag.record.connection.as_deref()) else {
            return;
        };
        if Path::new(&l.program).file_stem().is_some_and(|stem| stem == "ssh") {
            return;
        }
        let program = std::mem::replace(&mut l.program, "env".into());
        l.args.splice(0..0, [format!("CLAUDE_CONFIG_DIR={dir}"), program]);
    }

    /// Starts a session; blocks until its process runs and has the first prompt, or failed to.
    pub fn launch(&self, mut l: Launching) -> Result<(), String> {
        self.log_in(&mut l);
        let (reply, answer) = mpsc::channel();
        let order = Order::Launch(Box::new(l), reply);
        self.orders.send(order).map_err(|_| ENDED.to_string())?;
        answer.recv().map_err(|_| ENDED.to_string())?
    }

    /// Starts a session after `prepare` has given its program and arguments, and returns at
    /// once; one preparation per device runs at a time. A failure shows as a Closed event.
    pub fn launch_prepared(&self, l: Launching, device: &str, prepare: Prepare) -> Result<(), String> {
        let order = Order::Prepared(Box::new(l), device.into(), prepare);
        self.orders.send(order).map_err(|_| ENDED.to_string())
    }

    /// Sends a user message to a session; only between its turns (after a result line).
    pub fn send(&self, number: &str, text: &str) {
        self.order(number, Command::Send(text.into()));
    }

    /// Gives a session a message of the owner (R-125); blocks until the session task has taken or
    /// refused it. During a turn the message waits for the turn's end.
    pub fn say(&self, number: &str, text: &str) -> Result<(), String> {
        let (outcome, answer) = mpsc::channel();
        let order = Order::To(number.into(), Command::Say(text.into(), outcome));
        self.orders.send(order).map_err(|_| ENDED.to_string())?;
        // A command for no session, or for an ended one, is dropped and its reply channel with it.
        answer.recv().map_err(|_| format!("session {number} is finished"))?
    }

    /// Asks a session to stop its running turn (R-125); blocks until the session task has written
    /// the request or failed to.
    pub fn interrupt(&self, number: &str) -> Result<(), String> {
        let (outcome, answer) = mpsc::channel();
        let order = Order::To(number.into(), Command::Interrupt(outcome));
        self.orders.send(order).map_err(|_| ENDED.to_string())?;
        // A command for no session, or for an ended one, is dropped and its reply channel with it.
        answer.recv().map_err(|_| format!("session {number} is finished"))?
    }

    /// Answers the session's oldest open request with the owner's reply (R-139); blocks until the
    /// session task has answered. After an error the request, if any, stays open.
    pub fn answer(&self, number: &str, reply: kapel_sessions::OwnerReply) -> Result<(), String> {
        // Held over the reply: no kept answer is delivered in between.
        let _kept = self.kept();
        self.pass(number, reply)
    }

    /// Passes a reply to the session task and waits for its outcome.
    fn pass(&self, number: &str, reply: kapel_sessions::OwnerReply) -> Result<(), String> {
        let (outcome, answer) = mpsc::channel();
        let order = Order::To(number.into(), Command::Answer(reply, outcome));
        self.orders.send(order).map_err(|_| ENDED.to_string())?;
        // A command for no session, or for an ended one, is dropped and its reply channel with it.
        answer
            .recv()
            .map_err(|_| format!("there is no live session {number}"))?
    }

    /// The questions of the session's oldest open request; empty if that is no question, or if
    /// the session has no open request or has ended (R-124, R-139).
    pub fn asks(&self, number: &str) -> Vec<Ask> {
        // The map stays usable whatever a panicking holder of the lock did.
        let asked = self.asked.questions.lock().unwrap_or_else(PoisonError::into_inner);
        asked.get(number).cloned().unwrap_or_default()
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        // The lists stay usable whatever a panicking holder of the lock did.
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the question `request` stands among the open requests of the session; 0 is the oldest.
    fn place(&self, number: &str, request: &str) -> Option<usize> {
        self.asked.requests().get(number)?.iter().position(|id| id == request)
    }

    /// Keeps `why`, the denial that answers the question `request` of the session, until
    /// `deliver_kept`; it is dropped at once if that question is not open.
    pub(crate) fn keep_answer(&self, number: &str, request: &str, why: String) {
        let mut kept = self.kept();
        if self.place(number, request).is_some() {
            kept.waiting.push((number.into(), request.into(), why));
        } else {
            kept.dropped.push((number.into(), request.into(), GONE.into()));
        }
    }

    /// Delivers each kept answer whose question is the oldest open request of its session; one behind
    /// an older request stays kept. Returns each dropped answer: session, request id and why.
    pub(crate) fn deliver_kept(&self) -> Vec<(String, String, String)> {
        let mut kept = self.kept();
        let mut lost = std::mem::take(&mut kept.dropped);
        for (number, request, why) in std::mem::take(&mut kept.waiting) {
            match self.place(&number, &request) {
                Some(0) => {
                    if let Err(error) = self.pass(&number, kapel_sessions::OwnerReply::Deny(why)) {
                        lost.push((number, request, error));
                    }
                }
                Some(_) => kept.waiting.push((number, request, why)),
                // An ended session has no open request either.
                None => lost.push((number, request, GONE.into())),
            }
        }
        lost
    }

    /// The conversation of a session this host has started, live or ended (R-125). It is open
    /// for a live session without a unit: a creation one, or an owner one while its turn runs.
    pub fn talk(&self, number: &str) -> Option<Conversation> {
        let mut talk = self.asked.transcripts.get(number)?;
        let unitless = self.asked.unitless.lock().unwrap_or_else(PoisonError::into_inner);
        let takes = number.starts_with("creation-") || number.starts_with("owner-") && talk.busy;
        talk.open = takes && unitless.contains(number) && self.asked.transcripts.live(number);
        Some(talk)
    }

    /// Whether this host runs the session now, as against only keeping its file.
    pub fn runs(&self, number: &str) -> bool {
        self.asked.transcripts.live(number)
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

impl Drop for Host {
    fn drop(&mut self) {
        // Closes the order channel, which ends the host thread.
        self.orders = unbounded_channel().0;
        let Some(thread) = self.thread.take() else {
            return;
        };
        let deadline = Instant::now() + JOINING;
        while !thread.is_finished() {
            if Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // A thread that panicked has dropped its sessions on the way out.
        drop(thread.join());
    }
}

/// Runs the orders until the Host is dropped, then closes every session; the task of one that does
/// not close in time is dropped, and a dropped session kills its process.
async fn serve(mut orders: UnboundedReceiver<Order>, seen: mpsc::Sender<HostEvent>, asked: Asked) {
    let mut sessions = Sessions::new();
    let mut tasks = JoinSet::new();
    // The preparation locks, by device.
    let mut devices = HashMap::new();
    while let Some(order) = orders.recv().await {
        drop_ended(&mut sessions);
        while tasks.try_join_next().is_some() {}
        match order {
            Order::Launch(l, reply) => {
                let (commands, received) = unbounded_channel();
                sessions.insert(l.tag.record.number.clone(), commands);
                tasks.spawn(run(*l, reply, received, seen.clone(), asked.clone()));
            }
            Order::Prepared(l, device, prepare) => {
                let (commands, received) = unbounded_channel();
                sessions.insert(l.tag.record.number.clone(), commands);
                let lock = Arc::clone(devices.entry(device).or_default());
                tasks.spawn(run_prepared(*l, lock, prepare, received, seen.clone(), asked.clone()));
            }
            Order::To(number, command) => {
                if let Some(session) = sessions.get(&number) {
                    // A session that has ended takes no commands; its Closed event said so.
                    drop(session.send(command));
                }
            }
        }
    }
    // A session whose command sender is gone closes itself and reaps its process.
    drop(sessions);
    let closed = async { while tasks.join_next().await.is_some() {} };
    if tokio::time::timeout(CLOSING, closed).await.is_err() {
        tasks.shutdown().await;
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::sessiontask::tests::launching;
    use kapel_claude::{Incoming, outgoing};
    use kapel_link::{ConversationEntry, OpenAsk};
    use kapel_sessions::OwnerReply;
    use serde_json::{Value, json};

    /// The upper limit of a wait for session events; generous for a loaded machine.
    const LIMIT: Duration = Duration::from_secs(120);

    /// Polls the host until it has shown `count` events of session 7 or owner-7.
    fn polled(host: &Host, count: usize) -> Vec<Seen> {
        let deadline = Instant::now() + LIMIT;
        let mut seen = Vec::new();
        while seen.len() < count && Instant::now() < deadline {
            for event in host.drain() {
                assert!(event.tag.record.number.ends_with('7'));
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

    /// A stand-in that starts a background sleep, tells both process ids and waits.
    const SLEEPING: &str = r#"sleep 30 & printf '{"type":"echo","shell":"%s","sleep":"%s"}\n' $$ $!; wait"#;

    fn alive(pid: &str) -> std::io::Result<bool> {
        let probe = std::process::Command::new("sh")
            .args(["-c", r#"kill -0 "$0" 2>/dev/null"#, pid])
            .status()?;
        Ok(probe.success())
    }

    #[test]
    fn a_dropped_host_has_ended_its_sessions_and_their_helpers() -> Result<(), Box<dyn std::error::Error>> {
        let host = Host::new()?;
        let mut l = launching("sh")?;
        l.args = vec!["-c".into(), SLEEPING.into()];
        host.launch(l)?;
        let seen = polled(&host, 1);
        let [Seen::Line(Incoming::Other(echo))] = seen.as_slice() else {
            return Err("no process ids".into());
        };
        let shell = echo["shell"].as_str().ok_or("no shell id")?;
        let helper = echo["sleep"].as_str().ok_or("no sleep id")?;
        assert!(alive(shell)? && alive(helper)?);
        drop(host);
        assert!(!alive(shell)?);
        // The killed helper is not a child of this process: init reaps it a moment later.
        let deadline = Instant::now() + Duration::from_secs(1);
        while alive(helper)? && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!alive(helper)?);
        Ok(())
    }

    /// A stand-in that tells its config folder on a user message.
    const TELLING: &str = r#"while read -r line; do case "$line" in
        *'"type":"user"'*) printf '{"type":"echo","dir":"%s"}\n' "$CLAUDE_CONFIG_DIR" ;;
    esac; done"#;

    #[test]
    fn only_a_session_of_a_mapped_connection_sees_its_config_folder() -> Result<(), Box<dyn std::error::Error>> {
        let dirs = HashMap::from([("mapped".to_string(), "/logins/mapped".to_string())]);
        let inherited = std::env::var("CLAUDE_CONFIG_DIR").unwrap_or_default();
        for (connection, want) in [("mapped", "/logins/mapped"), ("other", inherited.as_str())] {
            let host = Host::new()?.with_connection_dirs(dirs.clone());
            let mut l = launching("sh")?;
            l.tag.record.connection = Some(connection.into());
            l.args = vec!["-c".into(), TELLING.into()];
            host.launch(l)?;
            let seen = polled(&host, 1);
            assert!(matches!(seen.as_slice(), [Seen::Line(Incoming::Other(echo))] if echo["dir"] == want));
        }
        Ok(())
    }

    #[test]
    fn a_session_started_after_a_login_folder_is_set_runs_under_it() -> Result<(), Box<dyn std::error::Error>> {
        let host = Host::new()?;
        host.set_connection_dir("late", "/logins/late");
        let mut l = launching("sh")?;
        l.tag.record.connection = Some("late".into());
        l.args = vec!["-c".into(), TELLING.into()];
        host.launch(l)?;
        let seen = polled(&host, 1);
        assert!(matches!(seen.as_slice(), [Seen::Line(Incoming::Other(echo))] if echo["dir"] == "/logins/late"));
        Ok(())
    }

    /// A stand-in that asks to use the tool `$0` on a user message and echoes each answer it gets.
    const ASKING: &str = r#"while read -r line; do case "$line" in
        *'"type":"user"'*) echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"'"$0"'","input":{"questions":[{"question":"a?"}]}}}' ;;
        *'"type":"control_response"'*) printf '{"type":"echo","got":%s}\n' "$line" ;;
    esac; done"#;

    /// A host whose session 7 has asked to use `tool` and waits for an answer.
    fn waiting(tool: &str) -> Result<Host, Box<dyn std::error::Error>> {
        let host = Host::new()?;
        let mut l = launching("sh")?;
        l.args = vec!["-c".into(), ASKING.into(), tool.into()];
        host.launch(l)?;
        let asked = polled(&host, 1);
        assert!(matches!(asked.as_slice(), [Seen::Line(Incoming::CanUseTool { .. })]));
        Ok(host)
    }

    /// Whether the host shows an answered request and then the stand-in got an allow with `input`.
    fn reached(host: &Host, input: &Value) -> Result<bool, serde_json::Error> {
        let want: Value = serde_json::from_str(&outgoing::allow_tool("q1", input))?;
        let seen = polled(host, 2);
        Ok(matches!(seen.as_slice(), [Seen::Answered, Seen::Line(Incoming::Other(echo))] if echo["got"] == want))
    }

    #[test]
    fn an_allow_reaches_the_session_and_an_unknown_number_is_an_error() -> Result<(), Box<dyn std::error::Error>> {
        let host = waiting("Bash")?;
        let unknown = host.answer("8", OwnerReply::Allow);
        assert_eq!(unknown, Err("there is no live session 8".into()));
        host.answer("7", OwnerReply::Allow)?;
        assert!(reached(&host, &json!({"questions": [{"question": "a?"}]}))?);
        Ok(())
    }

    fn the_question() -> Vec<Ask> {
        vec![Ask {
            question: "a?".into(),
            options: Vec::new(),
            multi: false,
        }]
    }

    #[test]
    fn only_an_open_question_of_a_live_session_is_asked() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(waiting("Bash")?.asks("7"), []);
        let host = waiting("AskUserQuestion")?;
        assert_eq!(host.asks("7"), the_question());
        assert_eq!(host.asks("8"), []);
        host.close("7");
        assert!(matches!(polled(&host, 1).as_slice(), [Seen::Closed(None)]));
        assert_eq!(host.asks("7"), []);
        Ok(())
    }

    #[test]
    fn a_refused_reply_leaves_the_question_open_for_a_text() -> Result<(), Box<dyn std::error::Error>> {
        let host = waiting("AskUserQuestion")?;
        let refused = host.answer("7", OwnerReply::Allow);
        assert_eq!(refused, Err("a question needs a text answer".into()));
        assert_eq!(host.asks("7"), the_question());
        // The first events after the refusal: it showed none and sent nothing.
        host.answer("7", OwnerReply::Text("Blue".into()))?;
        assert_eq!(host.asks("7"), []);
        let input = json!({"questions": [{"question": "a?"}], "answers": {"a?": "Blue"}});
        assert!(reached(&host, &input)?);
        Ok(())
    }

    #[test]
    fn a_dropped_answer_names_its_session_and_request() -> Result<(), Box<dyn std::error::Error>> {
        let host = waiting("AskUserQuestion")?;
        host.keep_answer("7", "q9", "late".into());
        host.keep_answer("8", "q1", "late".into());
        let lost = |number: &str, request: &str| (number.to_string(), request.to_string(), GONE.to_string());
        assert_eq!(host.deliver_kept(), [lost("7", "q9"), lost("8", "q1")]);
        Ok(())
    }

    #[test]
    fn an_owner_session_keeps_its_conversation_and_its_ask() -> Result<(), Box<dyn std::error::Error>> {
        let host = Host::new()?;
        let mut l = launching("sh")?;
        l.args = vec!["-c".into(), ASKING.into(), "AskUserQuestion".into()];
        l.tag.record.number = "owner-7".into();
        l.tag.unit = String::new();
        host.launch(l)?;
        assert_eq!(polled(&host, 1).len(), 1);
        let prompt = [ConversationEntry::Owner { text: "go".into() }];
        let ask = OpenAsk {
            notification: "session/owner-7".into(),
            tool: "AskUserQuestion".into(),
            line: String::new(),
            questions: the_question(),
        };
        let talk = host.talk("owner-7").ok_or("no conversation")?;
        assert_eq!((talk.entries.as_slice(), talk.open), (prompt.as_slice(), true));
        assert_eq!(talk.ask, Some(ask));
        host.close("owner-7");
        assert!(matches!(polled(&host, 1).as_slice(), [Seen::Closed(None)]));
        let talk = host.talk("owner-7").ok_or("no conversation")?;
        assert_eq!((talk.entries.as_slice(), talk.open), (prompt.as_slice(), false));
        assert_eq!(talk.ask, None);
        Ok(())
    }

    #[test]
    fn a_second_host_over_the_folder_shows_the_closed_conversation() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-host-kept-{}", std::process::id()));
        let host = Host::with_transcript_folder(&dir)?;
        let mut l = launching("sh")?;
        l.args = vec!["-c".into(), ASKING.into(), "AskUserQuestion".into()];
        l.tag.record.number = "owner-7".into();
        l.tag.unit = String::new();
        host.launch(l)?;
        assert_eq!(polled(&host, 1).len(), 1);
        host.close("owner-7");
        assert!(matches!(polled(&host, 1).as_slice(), [Seen::Closed(None)]));
        let before = host.talk("owner-7").ok_or("no conversation")?;
        let later = Host::with_transcript_folder(&dir)?;
        let after = later.talk("owner-7").ok_or("nothing kept")?;
        assert!(!before.entries.is_empty() && !after.open);
        assert_eq!(after.entries, before.entries);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }
}
