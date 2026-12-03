//! Stops the idle sub-centers once the usage reading reaches the threshold (R-016, R-039).

use crate::host::Host;
use crate::recover::program_event;
use kapel_core::core::{Core, CoreError};
use serde_json::json;

const STOPPED: &str = "subcenter_stopped";

/// At or above the threshold records `subcenter_stopped` and closes the host session of each idle sub-center, once;
/// one with active work is left until that work ends.
pub fn apply(
    core: &mut Core,
    project: &str,
    host: &Host,
    reading_percent: u32,
    stop_percent: u32,
) -> Result<(), CoreError> {
    if reading_percent < stop_percent {
        return Ok(());
    }
    for number in kapel_wire::substop::idle(core.events_after(0), project) {
        let stopped = core.events_after(0).iter().map(|r| r.event()).any(|e| {
            let session = e.data.as_ref().and_then(|data| data["session"].as_str());
            e.kind == STOPPED && e.project == project && session == Some(&number)
        });
        if !stopped {
            let mut event = program_event(project, STOPPED, None);
            event.data = Some(json!({"session": number, "percent": reading_percent}));
            core.record(event)?;
            host.close(&number);
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Seen;
    use crate::sessiontask::tests::launching;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use kapel_wire::active::{ActiveKind, record_active_ended, record_active_started};
    use kapel_wire::session::record_created;
    use std::time::{Duration, Instant};

    /// The sessions and percents of the `subcenter_stopped` events.
    fn stops(core: &Core) -> Vec<serde_json::Value> {
        let events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.kind == STOPPED)
            .filter_map(|e| e.data.clone())
            .collect()
    }

    /// Whether the host shows within ten seconds that the session `number` closed.
    fn closed(host: &Host, number: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let mut events = host.drain().into_iter();
            if events.any(|e| e.tag.record.number == number && matches!(e.seen, Seen::Closed(_))) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn only_an_idle_subcenter_is_stopped_and_the_busy_one_after_its_line() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("substop", "idle")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let host = Host::new()?;
        let mut launch = launching("sh")?;
        launch.tag.record.role = Role::Center;
        let center = launch.tag.record.clone();
        launch.tag.record.started_by = Some("1".into());
        let idle = launch.tag.record.clone();
        let mut busy = idle.clone();
        busy.number = "8".into();
        let mut main = center;
        main.number = "1".into();
        for record in [&main, &idle, &busy] {
            record_created(&mut core, record, "p")?;
        }
        host.launch(launch)?;
        record_active_started(&mut core, "p", ActiveKind::Line, "L1", None, "8")?;

        apply(&mut core, "p", &host, 98, 99)?;
        assert_eq!(stops(&core), Vec::<serde_json::Value>::new());
        apply(&mut core, "p", &host, 99, 99)?;
        apply(&mut core, "p", &host, 99, 99)?;
        assert_eq!(stops(&core), [json!({"session": "7", "percent": 99})]);
        assert!(closed(&host, "7"));
        record_active_ended(&mut core, "p", ActiveKind::Line, "L1")?;
        apply(&mut core, "p", &host, 100, 99)?;
        let want = [
            json!({"session": "7", "percent": 99}),
            json!({"session": "8", "percent": 100}),
        ];
        assert_eq!(stops(&core), want);
        Ok(())
    }
}
