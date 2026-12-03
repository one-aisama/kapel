//! The size of the merge check window, folded from the journal (R-074, R-106).

use kapel_journal::{Event, Recorded};
use kapel_merge::window::{Grow, Shrink, Window, WindowRule};
use kapel_metrics::settings::{Change, Settings};
use serde_json::{Value, from_value};

const SHRINK: &str = "merge_window_shrink";
const GROW: &str = "merge_window_grow";

/// A value setting as a window count; a larger value is the largest count.
fn count(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn change_of(event: &Event) -> Option<Change> {
    let data = (event.kind == "setting_changed").then(|| event.data.clone())??;
    from_value(data).ok()
}

/// The check window of `project` after its merges and failed merges: at least 1, and not above
/// `free_capacity` when that is 1 or more. A journaled change of the rule applies from the next step on.
pub fn window_size(events: &[Recorded], project: &str, settings: &Settings, free_capacity: u32) -> u32 {
    let all = events.iter().map(Recorded::event);
    let events: Vec<&Event> = all.filter(|e| e.project == project).collect();
    // The value before the first journaled change; without one, the current value.
    let initial = |name: &str| {
        let first = events.iter().filter_map(|e| change_of(e)).find(|c| c.name == name);
        first.map(|c| c.was).or_else(|| settings.get(name)).unwrap_or_default()
    };
    let (mut shrink, mut grow) = (initial(SHRINK), initial(GROW));
    let mut window = Window {
        size: count(settings.get("merge_window").unwrap_or_default()),
        rule: WindowRule::default(),
    };
    for (at, event) in events.iter().enumerate() {
        match change_of(event) {
            Some(c) if c.name == SHRINK => shrink = c.became,
            Some(c) if c.name == GROW => grow = c.became,
            _ => {}
        }
        window.set_rule(WindowRule {
            on_failure: match count(shrink) {
                0 => Shrink::Halve,
                n => Shrink::Set(n),
            },
            on_success: Grow::Add(count(grow)),
            ..WindowRule::default()
        });
        if event.kind == "merge_failed" {
            window.size = window.next_on_failure();
        }
        for _ in 0..merged_changes(event, &events[at + 1..]) {
            window.size = window.next_on_success(free_capacity);
        }
    }
    window.clamp(free_capacity)
}

/// The plan units a main move merged: rollbacks and a move that failed later count for nothing.
fn merged_changes(event: &Event, later: &[&Event]) -> usize {
    let new = |e: &Event| e.data.as_ref().map(|d| d["new"].clone());
    let failed = || {
        later
            .iter()
            .any(|e| e.kind == "main_move_failed" && new(e) == new(event))
    };
    if event.kind != "main_move_started" || failed() {
        return 0;
    }
    let units = event.data.as_ref().and_then(|d| d["units"].as_array());
    let named = units.into_iter().flatten().filter_map(Value::as_str);
    named.filter(|unit| !unit.ends_with("-rollback")).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::settingslog::change_setting;
    use crate::testdir::TestDir;
    use kapel_core::core::{Core, CoreError};
    use kapel_model::Role;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn record(core: &mut Core, project: &str, kind: &str, data: Value) -> Result<(), CoreError> {
        core.record(draft_in(project, kind, Role::Program, None, data))
            .map(drop)
    }

    fn merge(core: &mut Core, unit: &str, new: &str) -> Result<(), CoreError> {
        record(core, "p", "main_move_started", json!({"units": [unit], "new": new}))
    }

    #[test]
    fn a_failure_halves_a_success_adds_one_and_capacity_caps() -> R {
        let dir = TestDir::new("mergewindow", "steps")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let s = Settings::default();
        let size = |core: &Core, free| window_size(core.events_after(0), "p", &s, free);
        assert_eq!(size(&core, 10), 4);
        record(&mut core, "p", "merge_failed", json!({}))?;
        record(&mut core, "other", "merge_failed", json!({}))?;
        assert_eq!(size(&core, 10), 2);
        merge(&mut core, "U-1", "m1")?;
        merge(&mut core, "U-1-rollback", "m2")?;
        merge(&mut core, "U-2", "m3")?;
        record(&mut core, "p", "main_move_failed", json!({"new": "m3"}))?;
        assert_eq!(size(&core, 10), 3);
        assert_eq!((size(&core, 2), size(&core, 0)), (2, 1));
        Ok(())
    }

    #[test]
    fn a_changed_rule_applies_to_the_next_step() -> R {
        let dir = TestDir::new("mergewindow", "changed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut s = Settings::default();
        merge(&mut core, "U-1", "m1")?;
        change_setting(&mut core, &mut s, "p", GROW, 3, "owner", "faster", 1)?;
        assert_eq!(window_size(core.events_after(0), "p", &s, 20), 5);
        merge(&mut core, "U-2", "m2")?;
        assert_eq!(window_size(core.events_after(0), "p", &s, 20), 8);
        change_setting(&mut core, &mut s, "p", SHRINK, 1, "owner", "careful", 2)?;
        record(&mut core, "p", "merge_failed", json!({}))?;
        assert_eq!(window_size(core.events_after(0), "p", &s, 20), 1);
        Ok(())
    }
}
