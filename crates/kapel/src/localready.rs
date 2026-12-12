//! The check of this device at a start without a project: offers its connection or says what is missing (R-062, R-140).

use crate::devcheck::{LocalCheck, check_local_device};
use crate::idlesessions::{Gate, ON_CHANGE};
use kapel_core::core::{Core, CoreError};
use kapel_device::DeviceId;
use kapel_device::probecard::missing_for_sessions;
use kapel_journal::KAPEL_WIDE;
use kapel_system::connection::{ADDED, first_event};
use kapel_system::envlink::Environments;
use kapel_wire::device::device_event;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_word::{InboxItem, InboxKind};
use serde_json::{Value, json};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

/// The id of the inbox item that names the commands this device lacks (R-017).
const ITEM: &str = "local-programs-missing";

/// Checks this device with the command `claude` and records what follows; what the journal already says is not
/// repeated.
pub fn check(core: &mut Core, claude: &str, config_text: &str) -> Result<(), String> {
    apply(core, &check_local_device(claude, "kapel", "1", config_text)?)
}

/// Records what a check of the local device found.
fn apply(core: &mut Core, found: &LocalCheck) -> Result<(), String> {
    let missing = missing_for_sessions(&found.card);
    record(core, &found.card.id, &missing).map_err(|e| format!("the record of the local device check: {e}"))
}

/// How often a rejected local device is checked again (R-062).
const RECHECK_EVERY: Duration = Duration::from_secs(60);

/// The cadence of the new checks: asks for one once the interval has passed since the last ask.
pub struct Cadence {
    every: Duration,
    last: Option<Instant>,
}

impl Cadence {
    pub fn new(every: Duration) -> Cadence {
        Cadence { every, last: None }
    }

    /// True when a check is due at `now`; the first call only starts the interval, the start check came before it.
    pub fn due(&mut self, now: Instant) -> bool {
        let last = *self.last.get_or_insert(now);
        let due = now.saturating_duration_since(last) >= self.every;
        if due {
            self.last = Some(now);
        }
        due
    }
}

/// Whether the latest outcome of the local device in the journal is a `device_rejected` that a new check can lift:
/// every reason names a missing command.
pub fn rejected(core: &Core) -> bool {
    let mut events = core.events_after(0).iter().map(|r| r.event());
    let last = events.rfind(|e| {
        e.device.as_deref() == Some("local") && matches!(e.kind.as_str(), "device_confirmed" | "device_rejected")
    });
    last.is_some_and(|e| {
        let reason = e.data.as_ref().and_then(|d| d["reason"].as_str()).unwrap_or("");
        e.kind == "device_rejected" && reason.split(',').all(|r| r.ends_with("_missing"))
    })
}

/// The serve loop's watch over a rejected local device: the probe runs on its own thread, the turn records it.
pub struct LocalWatch {
    claude: String,
    config: String,
    cadence: Cadence,
    running: Option<Receiver<Result<LocalCheck, String>>>,
    gate: Gate,
    rejected: bool,
}

impl LocalWatch {
    pub fn new(claude: String, config: String) -> LocalWatch {
        LocalWatch {
            claude,
            config,
            cadence: Cadence::new(RECHECK_EVERY),
            running: None,
            gate: Gate::default(),
            rejected: false,
        }
    }

    /// One turn: records a finished probe, or starts one when the device is rejected and a check is due.
    pub fn tick(&mut self, core: &mut Core) {
        if let Some(running) = &self.running {
            match running.try_recv() {
                Ok(found) => {
                    self.running = None;
                    if let Err(error) = found.and_then(|found| apply(core, &found)) {
                        eprintln!("kapel serve: the local device is not checked: {error}");
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.running = None,
            }
            return;
        }
        if let Some(found) = self.gate.pass(core, 0, ON_CHANGE, |core| rejected(core)) {
            self.rejected = found;
        }
        if self.rejected && self.cadence.due(Instant::now()) {
            let (claude, config) = (self.claude.clone(), self.config.clone());
            let (send, receive) = channel();
            std::thread::spawn(move || {
                // The receiver is gone only when the loop has ended.
                drop(send.send(check_local_device(&claude, "kapel", "1", &config)));
            });
            self.running = Some(receive);
        }
    }
}

/// The outcome, the inbox item and the first connection that follow from the missing commands.
fn record(core: &mut Core, id: &DeviceId, missing: &[&str]) -> Result<(), CoreError> {
    let waiting: Option<String> = waiting_from_events(core.events_after(0))
        .into_iter()
        .find(|item| item.id == ITEM)
        .map(|item| item.title);
    if missing.is_empty() {
        record_outcome(core, id, "device_confirmed", json!({}))?;
        if waiting.is_some() {
            record_withdrawal(core, KAPEL_WIDE, ITEM, "the commands are found")?;
        }
        return offer_connection(core);
    }
    let reasons: Vec<String> = missing.iter().map(|name| format!("{name}_missing")).collect();
    record_outcome(core, id, "device_rejected", json!({ "reason": reasons.join(",") }))?;
    let title = format!(
        "The device failed to run: {}. Start Kapel again after they work or are put on the PATH",
        missing.join(", ")
    );
    match waiting {
        Some(old) if old == title => return Ok(()),
        Some(_) => record_withdrawal(core, KAPEL_WIDE, ITEM, "the missing commands changed")?,
        None => {}
    }
    let item = InboxItem::new(ITEM, KAPEL_WIDE, InboxKind::DeviceNeeded, &title, id.as_str())
        .map_err(|error| CoreError::JournalFault(format!("{error:?}")))?;
    record_item(core, &item)
}

/// Records the outcome unless the latest outcome of the device already says it; any confirmation counts.
fn record_outcome(core: &mut Core, id: &DeviceId, kind: &str, data: Value) -> Result<(), CoreError> {
    let mut events = core.events_after(0).iter().map(|r| r.event());
    let last = events.rfind(|e| {
        e.device.as_deref() == Some(id.as_str()) && matches!(e.kind.as_str(), "device_confirmed" | "device_rejected")
    });
    if last.is_some_and(|e| e.kind == kind && (kind == "device_confirmed" || e.data.as_ref() == Some(&data))) {
        return Ok(());
    }
    core.record(device_event(kind, id, data)).map(drop)
}

/// Records the first connection when none was ever added and Claude Code is connected (R-140, R-142).
fn offer_connection(core: &mut Core) -> Result<(), CoreError> {
    let events = core.events_after(0);
    let added = events.iter().any(|r| r.event().kind == ADDED);
    if added || !Environments::from_events(events).is_connected("claude_code") {
        return Ok(());
    }
    core.record(first_event()).map(drop)
}

// The confirmed case needs the real git, bwrap and socat of a Linux build machine.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::firststart::prepare;
    use crate::testdir::TestDir;
    use kapel_system::connection::Connections;
    use std::process::Command;

    fn data_of(core: &Core, kind: &str) -> Vec<Option<Value>> {
        let events = core.events_after(0).iter().map(|r| r.event());
        events.filter(|e| e.kind == kind).map(|e| e.data.clone()).collect()
    }

    /// Checks twice; the second call must add nothing.
    fn check_twice(core: &mut Core, claude: &str) -> Result<(), String> {
        check(core, claude, "")?;
        let first = core.events_after(0).len();
        check(core, claude, "")?;
        assert_eq!(core.events_after(0).len(), first);
        Ok(())
    }

    #[test]
    fn an_absent_claude_is_named_once_and_a_found_one_confirms_and_connects() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("kapel-localready", "start")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        prepare(&mut core)?;
        let claude = dir.join("claude");
        let path = claude.to_string_lossy();
        check_twice(&mut core, &path)?;
        let rejected = Some(json!({"reason": "claude_missing"}));
        assert_eq!(data_of(&core, "device_rejected"), [rejected]);
        let items = waiting_from_events(core.events_after(0));
        let named: Vec<_> = items.iter().map(|i| (i.id.as_str(), i.kind.as_str())).collect();
        assert_eq!(named, [(ITEM, "device_needed")]);
        assert!(items[0].title.contains("failed to run: claude") && !items[0].title.contains("not found"));
        assert!(items[0].title.contains("PATH"));
        assert!(data_of(&core, "device_confirmed").is_empty() && data_of(&core, ADDED).is_empty());
        // A child sh writes the script, so this process never holds it open for writing.
        let write = r#"printf '#!/bin/sh\necho "2.1.0 (Claude Code)"\n' > "$1" && chmod +x "$1""#;
        let written = Command::new("sh").args(["-c", write, "sh"]).arg(&claude).status()?;
        assert!(written.success());
        check_twice(&mut core, &path)?;
        assert_eq!(data_of(&core, "device_confirmed"), [Some(json!({}))]);
        assert_eq!(data_of(&core, "inbox_item_withdrawn").len(), 1);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        let connections = Connections::from_events(core.events_after(0));
        let names: Vec<_> = connections.list().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["claude_code"]);
        Ok(())
    }

    #[test]
    fn a_changed_list_of_missing_commands_replaces_the_item_and_the_same_list_adds_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-localready", "changed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        prepare(&mut core)?;
        let id = DeviceId::new("local").map_err(|e| format!("{e:?}"))?;
        record(&mut core, &id, &["claude"])?;
        record(&mut core, &id, &["claude", "git"])?;
        let items = waiting_from_events(core.events_after(0));
        assert_eq!(items.len(), 1);
        assert!(items[0].title.contains("claude, git"));
        let count = core.events_after(0).len();
        record(&mut core, &id, &["claude", "git"])?;
        assert_eq!(core.events_after(0).len(), count);
        Ok(())
    }

    #[test]
    fn a_connect_checks_the_device_again_and_a_claude_put_on_the_path_confirms_it()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::host::Host;
        use crate::pageslive::HostLive;
        use kapel_pages::live::Live;
        use std::sync::Arc;
        let dir = TestDir::new("kapel-localready", "connect")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        prepare(&mut core)?;
        let claude = dir.join("claude");
        let path = claude.to_string_lossy().to_string();
        check(&mut core, &path, "")?;
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        let write = r#"printf '#!/bin/sh\necho "2.1.0 (Claude Code)"\n' > "$1" && chmod +x "$1""#;
        assert!(
            Command::new("sh")
                .args(["-c", write, "sh"])
                .arg(&claude)
                .status()?
                .success()
        );
        let mut live = HostLive::new(Arc::new(Host::new()?)).with_local_check(path, String::new());
        live.recheck_local(&mut core);
        assert_eq!(data_of(&core, "device_confirmed"), [Some(json!({}))]);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }
}

#[cfg(test)]
mod cadence_tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn a_check_is_due_only_after_the_interval() {
        let mut cadence = Cadence::new(Duration::from_secs(60));
        let start = Instant::now();
        assert!(!cadence.due(start));
        assert!(!cadence.due(start + Duration::from_secs(59)));
        assert!(cadence.due(start + Duration::from_secs(60)));
        assert!(!cadence.due(start + Duration::from_secs(61)));
    }

    #[test]
    fn only_a_rejected_latest_outcome_asks_for_a_check() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-localready", "cadence")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let id = DeviceId::new("local").map_err(|e| e.to_string())?;
        assert!(!rejected(&core));
        core.record(device_event(
            "device_rejected",
            &id,
            json!({"reason": "claude_version_not_pinned"}),
        ))?;
        assert!(!rejected(&core));
        let mut watch = LocalWatch::new("claude".to_string(), String::new());
        watch.tick(&mut core);
        assert!(watch.running.is_none());
        core.record(device_event(
            "device_rejected",
            &id,
            json!({"reason": "claude_missing"}),
        ))?;
        assert!(rejected(&core));
        core.record(device_event("device_confirmed", &id, json!({})))?;
        assert!(!rejected(&core));
        Ok(())
    }
}
