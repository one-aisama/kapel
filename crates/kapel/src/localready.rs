//! The check of this device at a start without a project: offers its connection or says what is missing (R-062, R-140).

use crate::devcheck::check_local_device;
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

/// The id of the inbox item that names the commands this device lacks (R-017).
const ITEM: &str = "local-programs-missing";

/// Checks this device with the command `claude` and records what follows; what the journal already says is not
/// repeated.
pub fn check(core: &mut Core, claude: &str, config_text: &str) -> Result<(), String> {
    let found = check_local_device(claude, "kapel", "1", config_text)?;
    let missing = missing_for_sessions(&found.card);
    record(core, &found.card.id, &missing).map_err(|e| format!("the record of the local device check: {e}"))
}

/// The outcome, the inbox item and the first connection that follow from the missing commands.
fn record(core: &mut Core, id: &DeviceId, missing: &[&str]) -> Result<(), CoreError> {
    let waiting = waiting_from_events(core.events_after(0))
        .iter()
        .any(|item| item.id == ITEM);
    if missing.is_empty() {
        record_outcome(core, id, "device_confirmed", json!({}))?;
        if waiting {
            record_withdrawal(core, KAPEL_WIDE, ITEM, "the commands are found")?;
        }
        return offer_connection(core);
    }
    let reasons: Vec<String> = missing.iter().map(|name| format!("{name}_missing")).collect();
    record_outcome(core, id, "device_rejected", json!({ "reason": reasons.join(",") }))?;
    if waiting {
        return Ok(());
    }
    let title = format!(
        "Commands not found on this device: {}. Start Kapel again after they are installed or put on the PATH",
        missing.join(", ")
    );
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
        assert!(items[0].title.contains("claude") && items[0].title.contains("PATH"));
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
