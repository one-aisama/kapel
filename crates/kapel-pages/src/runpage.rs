//! The Run page of one run: its unit, device, state, outcome and tests, from the journal (R-104).

use crate::attemptfold::Attempt;
use crate::attemptpage::{follow, named, run_id};
use kapel_journal::{KAPEL_WIDE, Recorded};
use kapel_link::RunPage;

/// The page of run `run`; the reason when the project never queued it.
pub fn page(events: &[Recorded], project: &str, run: &str) -> Result<RunPage, String> {
    let unknown = || format!("no run {run}");
    let at = events
        .iter()
        .map(Recorded::event)
        .position(|event| event.project == project && event.kind == "run_queued" && event.run.as_deref() == Some(run))
        .ok_or_else(unknown)?;
    let queued = events[at].event();
    let unit = named(queued);
    // A gate run carries no attempt of its own: it belongs to the one its unit was in when it was queued.
    let earlier = || {
        let before = events[..at].iter().rev().map(Recorded::event);
        let mut own = before.filter(|e| e.project == project && e.unit.as_deref() == unit);
        own.find_map(|e| e.attempt)
    };
    let attempt = queued.attempt.or_else(earlier);
    let (mut runs, mut device, mut fold) = (Vec::new(), None, Attempt::default());
    for event in events.iter().map(Recorded::event) {
        if event.project != project && event.project != KAPEL_WIDE {
            continue;
        }
        follow(&mut runs, event, unit);
        if run_id(event).as_deref() == Some(run) {
            match event.kind.as_str() {
                "run_queued" | "run_returned" => device = None,
                "run_started" | "run_finished" | "run_cancelled" => device = event.device.clone().or(device),
                _ => {}
            }
        }
        let own = unit.is_some() && event.unit.as_deref() == unit && event.attempt == attempt;
        if own && event.kind.starts_with("gate_test") {
            fold.apply(event);
        }
    }
    let found = runs.into_iter().find(|r| r.id == run).ok_or_else(unknown)?;
    // The Run page calls a queued run a waiting one.
    let state = found.state.replace("queued", "waiting");
    Ok(RunPage {
        id: found.id,
        unit: unit.map(str::to_owned),
        attempt,
        device,
        state,
        outcome: found.outcome,
        tests: fold.tests,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_link::TestState::{Failed, Passed, Pending, Running};
    use serde_json::{Value, json};
    use std::path::PathBuf;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_run_shows_its_state_device_outcome_and_the_tests_of_its_attempt() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-runpage-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut put = |kind: &str, unit: Option<&str>, mut event: Value| {
            event["seq"] = 0.into();
            event["kind"] = kind.into();
            event["project"] = "p".into();
            event["unit"] = unit.into();
            event["who"] = json!({"role": "program"});
            core.record(serde_json::from_value(event)?)?;
            Ok::<_, Box<dyn std::error::Error>>(core.events_after(0).to_vec())
        };
        let unit = Some("U-1");
        put("run_queued", unit, json!({"run": "1"}))?;
        put("gate_tests_planned", unit, json!({"data": {"tests": ["old"]}}))?;
        put("run_queued", unit, json!({"run": "2"}))?;
        put("run_queued", None, json!({"run": "3", "data": {"unit": "U-1"}}))?;
        put("gate_tests_planned", unit, json!({"data": {"tests": ["a", "b"]}}))?;
        put("run_started", None, json!({"run": "3", "device": "d"}))?;
        let events = put("gate_test_started", unit, json!({"data": {"test": "a"}}))?;
        let seen = |events: &[Recorded], run: &str| {
            let page = page(events, "p", run)?;
            let tests: Vec<_> = page.tests.iter().map(|t| t.state).collect();
            let head = (page.unit, page.attempt, page.device, page.state, page.outcome);
            Ok::<_, String>((head, tests))
        };
        let head = |attempt, device: Option<&str>, state: &str, outcome: Option<&str>| {
            let text = |t: Option<&str>| t.map(str::to_owned);
            (text(unit), Some(attempt), text(device), state.to_owned(), text(outcome))
        };
        assert_eq!(
            seen(&events, "3")?,
            (head(2, Some("d"), "running", None), vec![Running, Pending])
        );
        assert_eq!(seen(&events, "1")?, (head(1, None, "waiting", None), vec![Pending]));
        put("run_returned", None, json!({"data": {"run": 3}}))?;
        let events = put("run_cancelled", None, json!({"run": "2"}))?;
        assert_eq!(seen(&events, "3")?.0, head(2, None, "waiting", None));
        assert_eq!(seen(&events, "2")?.0, head(2, None, "cancelled", None));
        let ended = json!([{"name": "a", "exit": 0}, {"name": "b", "exit": 1}]);
        put("gate_tests_finished", unit, json!({"data": {"tests": ended}}))?;
        let events = put(
            "run_finished",
            None,
            json!({"run": "3", "device": "d", "outcome": "red"}),
        )?;
        assert_eq!(
            seen(&events, "3")?,
            (head(2, Some("d"), "finished", Some("red")), vec![Passed, Failed])
        );
        assert!(page(&events, "p", "9").is_err() && page(&events, "q", "3").is_err());
        Ok(())
    }
}
