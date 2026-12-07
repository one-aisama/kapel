//! The one failure counter of a unit across all gates, rebuilt from the journal with its settings (R-048, R-059, R-119).

use crate::centercutapply::cuts_in_a_row;
use crate::settingslog::{SettingsLogError, settings_from_events};
use kapel_gate::counter::{CounterAction, CounterSettings, UnitCounter};
use kapel_journal::Recorded;
use kapel_metrics::kind;
use kapel_model::RunOutcome;

/// The counter of a unit, what its last failure asks of the center, and the attempts it has left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitFailures {
    pub counter: UnitCounter,
    pub action: CounterAction,
    pub returns_left: u32,
}

/// The counter limits of the project's journaled settings.
pub fn counter_settings(events: &[Recorded], project: &str) -> Result<CounterSettings, SettingsLogError> {
    let settings = settings_from_events(events, project)?;
    let get = |name| {
        let value = settings.get(name).and_then(|v| u32::try_from(v).ok());
        value.unwrap_or(u32::MAX)
    };
    Ok(CounterSettings {
        threshold: get("stuck_red_attempts"),
        cuts_before_stuck: get("cuts_before_stuck"),
        no_movement_threshold: get("no_movement_attempts"),
    })
}

/// Rebuilds the counter: one failure per attempt (closed by `run_finished`) with a red gate result or a rejected
/// review or nothing handed in, and one per failed merge. The owner's answer that releases the unit restarts the
/// failures. The cuts are the center cuts in a row that led to the unit.
pub fn unit_counter(events: &[Recorded], project: &str, unit: &str) -> Result<UnitFailures, SettingsLogError> {
    let settings = counter_settings(events, project)?;
    let cuts = cuts_in_a_row(events, project, unit);
    let mut counter = UnitCounter {
        cuts: u32::try_from(cuts).unwrap_or(u32::MAX),
        ..UnitCounter::default()
    };
    let mut action = CounterAction::Continue;
    let fail = |counter: &mut UnitCounter, action: &mut CounterAction, failed: Option<Vec<String>>| {
        if let Some(steps) = failed {
            *action = counter.record(&settings, "unit", RunOutcome::Red, &steps);
        }
    };
    // The failed step names of the attempt that is still open; `None` while it has not failed.
    let mut attempt: Option<Vec<String>> = None;
    // Nothing handed in by the run whose `run_finished` is still to come.
    let mut handless: Option<Vec<String>> = None;
    // The ids of the project's inbox items.
    let mut items = Vec::new();
    for event in events.iter().map(Recorded::event) {
        let data = event.data.clone().unwrap_or_default();
        let own = event.project == project;
        if own && event.kind == "inbox_item_added" {
            items.push(data["id"].clone());
        }
        // The answer is recorded outside the unit, so it names the unit and the item in its data.
        if event.kind == "inbox_item_answered" && data["unit_to_release"] == unit && items.contains(&data["item_id"]) {
            // The open failures happened before the answer: a cut they ask for still counts.
            fail(&mut counter, &mut action, attempt.take());
            fail(&mut counter, &mut action, handless.take());
            counter.resolve();
            action = CounterAction::Continue;
        }
        if !own || event.unit.as_deref() != Some(unit) {
            continue;
        }
        match event.kind.as_str() {
            kind::RUN_FINISHED => {
                fail(&mut counter, &mut action, attempt.take());
                attempt = handless.take();
            }
            "executor_gave_up" => {
                handless.get_or_insert_with(|| vec!["no_hand_in".to_string()]);
            }
            "executor_unclear" => {
                handless.get_or_insert_with(|| vec!["unclear".to_string()]);
            }
            "gate_result" if data["outcome"] == "red" => {
                let names = data["failed_steps"].as_array().into_iter().flatten();
                let names = names.filter_map(|n| n.as_str().map(str::to_string));
                attempt.get_or_insert_default().extend(names);
            }
            "review_verdict" if data["accepted"] == false => {
                attempt.get_or_insert_default().push("review".to_string());
            }
            "merge_failed" => {
                fail(&mut counter, &mut action, attempt.take());
                fail(&mut counter, &mut action, Some(vec!["merge".to_string()]));
            }
            _ => {}
        }
    }
    fail(&mut counter, &mut action, attempt);
    fail(&mut counter, &mut action, handless);
    let returns_left = counter.returns_left(&settings);
    Ok(UnitFailures {
        counter,
        action,
        returns_left,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::settingslog::change_setting;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_gate::counter::StuckReason;
    use kapel_metrics::settings::Settings;
    use kapel_model::Role;
    use serde_json::{Value, json};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn journal(name: &str, events: &[(&str, Value)]) -> R<(TestDir, Core)> {
        let dir = TestDir::new("unitcounter", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (kind, data) in events {
            core.record(draft_in("p", kind, Role::Program, Some("U-1"), data.clone()))?;
        }
        Ok((dir, core))
    }

    /// One attempt whose gate is red on the step "test".
    fn red() -> [(&'static str, Value); 2] {
        let data = json!({"outcome": "red", "failed_steps": ["test"]});
        [(kind::RUN_FINISHED, json!({})), ("gate_result", data)]
    }

    #[test]
    fn red_attempts_on_different_gates_reach_the_threshold_and_cut_finer() -> R {
        let mut events = red().to_vec();
        events.push(("review_verdict", json!({"accepted": false})));
        events.push((kind::RUN_FINISHED, json!({})));
        events.push(("gate_result", json!({"outcome": "no_result"})));
        events.push(("review_verdict", json!({"accepted": false})));
        events.push((kind::RUN_FINISHED, json!({})));
        events.push(("gate_result", json!({"outcome": "no_result"})));
        let (_dir, mut core) = journal("gates", &events)?;
        let got = unit_counter(core.events_after(0), "p", "U-1")?;
        assert_eq!((got.counter.failures, got.returns_left), (2, 1));
        core.record(draft_in("p", "merge_failed", Role::Program, Some("U-1"), json!({})))?;
        let got = unit_counter(core.events_after(0), "p", "U-1")?;
        assert_eq!((got.action, got.counter.cuts), (CounterAction::CutFiner, 1));
        Ok(())
    }

    /// The action of a unit that `cuts` center cuts in a row led to, after three equal or different red attempts.
    fn after_cuts(name: &str, cuts: u32, same: bool) -> R<CounterAction> {
        let (_dir, mut core) = journal(name, &[])?;
        let line = ["U", "U-0", "U-1"];
        for pair in line[2 - cuts as usize..].windows(2) {
            let data = json!({"outcome": "cut", "ids": [pair[1]]});
            core.record(draft_in("p", "center_decision", Role::Center, Some(pair[0]), data))?;
        }
        for n in 0..3 {
            let step = if same { 0 } else { n };
            let data = json!({"outcome": "red", "failed_steps": [step.to_string()]});
            core.record(draft_in("p", kind::RUN_FINISHED, Role::Program, Some("U-1"), json!({})))?;
            core.record(draft_in("p", "gate_result", Role::Program, Some("U-1"), data))?;
        }
        Ok(unit_counter(core.events_after(0), "p", "U-1")?.action)
    }

    #[test]
    fn two_cuts_behind_give_stuck_and_the_same_steps_after_a_cut_give_no_movement() -> R {
        let stuck = |reason| CounterAction::Stuck {
            reason,
            analysis_required: true,
        };
        assert_eq!(after_cuts("two", 2, false)?, stuck(StuckReason::TwoCutsFailed));
        assert_eq!(after_cuts("same", 1, true)?, stuck(StuckReason::NoMovement));
        Ok(())
    }

    #[test]
    fn a_changed_setting_changes_the_threshold() -> R {
        let (_dir, mut core) = journal("setting", &[red(), red()].concat())?;
        let before = unit_counter(core.events_after(0), "p", "U-1")?;
        assert_eq!(before.action, CounterAction::Continue);
        let mut settings = Settings::default();
        change_setting(&mut core, &mut settings, "p", "stuck_red_attempts", 2, "owner", "w", 1)?;
        let after = unit_counter(core.events_after(0), "p", "U-1")?;
        assert_eq!(after.action, CounterAction::CutFiner);
        Ok(())
    }

    /// One run that ends with nothing handed in.
    fn no_hand_in(end: &'static str) -> [(&'static str, Value); 2] {
        [(end, json!({})), (kind::RUN_FINISHED, json!({}))]
    }

    #[test]
    fn runs_with_nothing_handed_in_count_and_the_owners_answer_restarts_them() -> R {
        let gave_up = no_hand_in("executor_gave_up");
        let (_dir, mut core) = journal("handless", &[gave_up.clone(), gave_up.clone()].concat())?;
        for (end, data) in no_hand_in("executor_unclear") {
            core.record(draft_in("p", end, Role::Program, Some("U-1"), data))?;
        }
        assert_eq!(
            unit_counter(core.events_after(0), "p", "U-1")?.action,
            CounterAction::CutFiner
        );
        let (_dir, mut core) = journal("answer", &[gave_up.clone(), gave_up.clone(), gave_up].concat())?;
        for (project, id) in [("other", "i-other"), ("p", "i-own")] {
            core.record(draft_in(
                project,
                "inbox_item_added",
                Role::Program,
                None,
                json!({"id": id}),
            ))?;
        }
        for (id, want) in [("i-other", CounterAction::CutFiner), ("i-own", CounterAction::Continue)] {
            let data = json!({"item_id": id, "unit_to_release": "U-1"});
            core.record(draft_in("kapel", "inbox_item_answered", Role::Owner, None, data))?;
            let got = unit_counter(core.events_after(0), "p", "U-1")?;
            assert_eq!((got.action, got.counter.cuts), (want, 1), "{id}");
        }
        Ok(())
    }
}
