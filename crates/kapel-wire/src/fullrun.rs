//! Snapshots of the main branch and the results of full runs in the journal (R-078, R-049, R-079, R-099).

use crate::base::draft_in;
use crate::planrebuild::Events;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, State};
use kapel_merge::snapshot::{Snapshot, SnapshotState, Tracker};
use kapel_model::{Role, UnitStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One effective merge: unit, merge commit, old commit.
pub type Merge = (String, String, String);

/// The journal's view of the merges and the full runs.
#[derive(Debug, Default)]
pub struct FullRuns {
    pub merged: Vec<Merge>,
    pub awaiting: Vec<Merge>,
    pub last_green_head: Option<String>,
    /// The merges since the last green snapshot without the rolled-back ones and their reverts; each
    /// with the guilty merge commits it holds that were reverted after it, in the order of the reverts.
    pub since_green: Vec<(Merge, Vec<String>)>,
    pub open_red: Option<Event>,
    /// The heads of the red snapshots that did not reproduce: each head is let through only once.
    pub unreproduced: Vec<String>,
    /// The commit of the newest main move that did not fail, a revert merge of a rollback included.
    pub newest_move: Option<String>,
}

/// Folds the project's events of the journal into its merges and the state of its full runs.
pub fn fold(core: &Core, project: &str) -> FullRuns {
    let events: Vec<&Event> = core.events_of(project).into_iter().map(Recorded::event).collect();
    let after = |at: usize, kind: &str, key: &str, want: &Value| {
        let named = |e: &&Event| e.kind == kind && e.data.as_ref().is_some_and(|d| &d[key] == want);
        events[at + 1..].iter().any(named)
    };
    let mut out = FullRuns::default();
    let mut unresolved = Vec::new();
    for (at, event) in events.iter().enumerate() {
        let data = event.data.clone().unwrap_or_default();
        let text = |key: &str| data[key].as_str().unwrap_or_default().to_string();
        if event.kind == "main_move_started" && !after(at, "main_move_failed", "new", &data["new"]) {
            let units = data["units"].as_array().into_iter().flatten().filter_map(Value::as_str);
            out.newest_move = Some(text("new"));
            out.merged
                .extend(units.map(|unit| (unit.to_string(), text("new"), text("old"))));
        }
        if event.kind == "snapshot_green" {
            out.last_green_head = event.commit.clone();
        }
        if event.kind == "snapshot_unreproduced" {
            out.unreproduced.push(text("head"));
        }
        let resolved = |kind: &str| after(at, kind, "snapshot", &data["number"]);
        if event.kind == "snapshot_red" && !resolved("unit_rolled_back") && !resolved("snapshot_unreproduced") {
            unresolved.extend(data["units"].as_array().into_iter().flatten().cloned());
            out.open_red = Some((*event).clone());
        }
    }
    let state = State::shared(core.events_after(0));
    let merged_now =
        |m: &&Merge| state.status_in(project, &m.0) == Some(UnitStatus::Merged) && !unresolved.contains(&json!(m.0));
    out.awaiting = out.merged.iter().filter(merged_now).cloned().collect();
    let green_at = out
        .last_green_head
        .as_ref()
        .and_then(|head| out.merged.iter().rposition(|m| &m.1 == head));
    out.since_green = standing(&out.merged, &events, green_at.map_or(0, |at| at + 1));
    out
}

/// The merges from `from` on that no rollback took out, each with the reverts its tree still lacks (R-079).
fn standing(merged: &[Merge], events: &[&Event], from: usize) -> Vec<(Merge, Vec<String>)> {
    let back = events.iter().filter(|e| e.kind == "unit_rolled_back");
    let rolled: Vec<&str> = back.filter_map(|e| e.unit.as_deref()).collect();
    // The rolled-back unit whose revert the merge of `unit` is.
    let reverted = |unit: &str| {
        let guilty = unit.strip_suffix("-rollback")?;
        rolled.iter().copied().find(|unit| *unit == guilty)
    };
    // The places of each guilty merge and of its revert merge.
    let spans: Vec<(usize, usize)> = (merged.iter().enumerate())
        .filter_map(|(to, merge)| {
            let guilty = reverted(&merge.0)?;
            Some((merged[..to].iter().rposition(|m| m.0 == guilty)?, to))
        })
        .collect();
    let kept = |m: &Merge| !rolled.contains(&m.0.as_str()) && reverted(&m.0).is_none();
    (merged.iter().enumerate().skip(from))
        .filter(|(_, merge)| kept(merge))
        .map(|(at, merge)| {
            let lacking = spans.iter().filter(|(guilty, to)| *guilty < at && at < *to);
            (
                merge.clone(),
                lacking.map(|(guilty, _)| merged[*guilty].1.clone()).collect(),
            )
        })
        .collect()
}

/// The next snapshot number: the journal's largest plus one.
fn next_number(core: &Core) -> u64 {
    let numbers = core.events_after(0).iter().map(|r| r.event());
    numbers
        .filter(|e| e.kind == "snapshot_taken")
        .filter_map(|e| e.data.as_ref()?["number"].as_u64())
        .max()
        .map_or(1, |n| n + 1)
}

fn write(core: &mut Core, project: &str, kind: &str, head: &str, data: Value) -> Result<(), CoreError> {
    let mut event = draft_in(project, kind, Role::Program, None, data);
    event.commit = Some(head.to_string());
    core.record(event).map(drop)
}

pub fn snapshot_taken(core: &mut Core, project: &str, head: &str, units: &[String]) -> Result<u64, CoreError> {
    let number = next_number(core);
    let data = json!({"number": number, "head": head, "units": units});
    write(core, project, "snapshot_taken", head, data).map(|()| number)
}

pub fn snapshot_green(
    core: &mut Core,
    project: &str,
    number: u64,
    head: &str,
    units: &[String],
    reused: bool,
) -> Result<(), CoreError> {
    let data = json!({"number": number, "head": head, "units": units, "reused": reused});
    write(core, project, "snapshot_green", head, data)
}

pub fn snapshot_red(
    core: &mut Core,
    project: &str,
    number: u64,
    head: &str,
    units: &[String],
) -> Result<(), CoreError> {
    snapshot_red_steps(core, project, number, head, units, &[])
}

/// A step of the full run that failed: its name and the command that ran it; no output is kept (R-079).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedStep {
    pub name: String,
    pub run: String,
}

/// Writes the red snapshot with the steps that failed, so a fix can be checked against them (R-079).
pub fn snapshot_red_steps(
    core: &mut Core,
    project: &str,
    number: u64,
    head: &str,
    units: &[String],
    steps: &[RedStep],
) -> Result<(), CoreError> {
    let data = json!({"number": number, "head": head, "units": units, "steps": steps});
    write(core, project, "snapshot_red", head, data)
}

/// The red steps of the snapshot_red event of this number; empty when the field is missing (old journals).
pub fn red_steps<'a>(events: impl Events<'a>, project: &str, number: u64) -> Vec<RedStep> {
    let red = events.into_iter().map(Recorded::event).find(|e| {
        let of_number = e.data.as_ref().is_some_and(|d| d["number"].as_u64() == Some(number));
        e.kind == "snapshot_red" && e.project == project && of_number
    });
    let steps = red.and_then(|e| e.data.as_ref()?.get("steps").cloned());
    steps.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

/// The red steps a fix unit must keep green: from the fix_unit_needed of `fix` (or of the whole fix when `fix` is a
/// cut part "<fix>-..."), the newest rollback of its unit before it, and the snapshot that rollback names (R-079).
pub fn red_steps_of_fix<'a>(events: impl Events<'a>, project: &str, fix: &str) -> Vec<RedStep> {
    let of_project = || {
        events
            .clone()
            .into_iter()
            .map(Recorded::event)
            .filter(|e| e.project == project)
    };
    let is_fix = |e: &Event| {
        let named = e.data.as_ref().and_then(|d| d["fix"].as_str());
        e.kind == "fix_unit_needed"
            && named.is_some_and(|n| n == fix || fix.strip_prefix(n).is_some_and(|r| r.starts_with('-')))
    };
    let Some(needed) = of_project().find(|e| is_fix(e)) else {
        return Vec::new();
    };
    let rolled = of_project()
        .filter(|e| e.kind == "unit_rolled_back" && e.unit == needed.unit && e.seq < needed.seq)
        .max_by_key(|e| e.seq);
    let number = rolled.and_then(|e| e.data.as_ref()?["snapshot"].as_u64());
    number.map(|n| red_steps(events, project, n)).unwrap_or_default()
}

/// The bisection of the red snapshot found its whole range green: the red is resolved (R-079, R-064).
pub fn snapshot_unreproduced(core: &mut Core, project: &str, number: u64, head: &str) -> Result<(), CoreError> {
    let data = json!({"snapshot": number, "head": head});
    write(core, project, "snapshot_unreproduced", head, data)
}

pub fn full_run_no_result(
    core: &mut Core,
    project: &str,
    number: u64,
    head: &str,
    units: &[String],
) -> Result<(), CoreError> {
    let data = json!({"number": number, "head": head, "units": units});
    write(core, project, "full_run_no_result", head, data)
}

/// Takes ONE snapshot of all awaiting units, headed at the newest main move; nothing when none await,
/// a red is open or a full run is going. The snapshot gets the journal's number and the tracker keeps it.
pub fn take_snapshot(core: &mut Core, project: &str, tracker: &mut Tracker) -> Result<Option<u64>, CoreError> {
    let runs = fold(core, project);
    let Some(head) = runs.newest_move.filter(|_| !runs.awaiting.is_empty()) else {
        return Ok(None);
    };
    if runs.open_red.is_some() || tracker.running.is_some() {
        return Ok(None);
    }
    let merged_units: Vec<String> = runs.awaiting.into_iter().map(|m| m.0).collect();
    let number = snapshot_taken(core, project, &head, &merged_units)?;
    tracker.accumulated.clear();
    tracker.snapshots.push(Snapshot {
        number: u32::try_from(number).unwrap_or(u32::MAX),
        head,
        merged_units,
        state: SnapshotState::Pending,
    });
    Ok(Some(number))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_journal::state::STATUS_KIND;
    use std::error::Error;

    type R = Result<(), Box<dyn Error>>;

    fn record(core: &mut Core, kind: &str, unit: Option<&str>, data: Value) -> Result<(), CoreError> {
        core.record(draft_in("kapel", kind, Role::Program, unit, data))
            .map(drop)
    }

    /// A merge of `unit` from `old` to `new`; the unit is Merged afterwards.
    fn merge(core: &mut Core, unit: &str, old: &str, new: &str) -> Result<(), CoreError> {
        record(
            core,
            "main_move_started",
            None,
            json!({"units": [unit], "old": old, "new": new}),
        )?;
        record(core, STATUS_KIND, Some(unit), json!({"status": UnitStatus::Merged}))
    }

    fn units(merges: &[Merge]) -> Vec<&str> {
        merges.iter().map(|m| m.0.as_str()).collect()
    }

    fn since(runs: &FullRuns) -> Vec<&str> {
        runs.since_green.iter().map(|(merge, _)| merge.0.as_str()).collect()
    }

    #[test]
    fn a_fold_on_a_growing_journal_equals_a_fresh_one() -> R {
        let dir = TestDir::new("fullrun", "growing")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        merge(&mut core, "U-1", "m0", "m1")?;
        assert_eq!(units(&fold(&core, "kapel").awaiting), ["U-1"]);
        merge(&mut core, "U-2", "m1", "m2")?;
        assert_eq!(units(&fold(&core, "kapel").awaiting), ["U-1", "U-2"]);
        record(
            &mut core,
            STATUS_KIND,
            Some("U-1"),
            json!({"status": UnitStatus::Dropped}),
        )?;
        let runs = fold(&core, "kapel");
        assert_eq!(units(&runs.awaiting), ["U-2"]);
        assert_eq!(units(&runs.merged), ["U-1", "U-2"]);
        Ok(())
    }

    #[test]
    fn a_fold_ignores_the_events_of_another_project() -> R {
        let dir = TestDir::new("fullrun", "two")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        merge(&mut core, "U-1", "m0", "m1")?;
        let alone = fold(&core, "kapel");
        let other = json!({"units": ["U-9"], "old": "x", "new": "y"});
        core.record(draft_in("other", "main_move_started", Role::Program, None, other))?;
        core.record(draft_in("other", "snapshot_green", Role::Program, None, json!({})))?;
        let mixed = fold(&core, "kapel");
        assert_eq!((&mixed.merged, &mixed.newest_move), (&alone.merged, &alone.newest_move));
        assert_eq!(mixed.last_green_head, alone.last_green_head);
        assert_eq!(units(&fold(&core, "other").merged), ["U-9"]);
        Ok(())
    }

    #[test]
    fn red_steps_come_back_by_number() -> R {
        let dir = TestDir::new("fullrun", "steps")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let step = RedStep {
            name: "tests".into(),
            run: "cargo test".into(),
        };
        snapshot_red_steps(
            &mut core,
            "kapel",
            1,
            "m1",
            &["U-1".into()],
            std::slice::from_ref(&step),
        )?;
        snapshot_red_steps(&mut core, "kapel", 2, "m2", &["U-2".into()], &[])?;
        assert_eq!(red_steps(core.events_after(0), "kapel", 1), [step]);
        assert!(red_steps(core.events_after(0), "kapel", 2).is_empty());
        assert!(red_steps(core.events_after(0), "other", 1).is_empty());
        let open = fold(&core, "kapel").open_red.and_then(|e| e.data?["number"].as_u64());
        assert_eq!(open, Some(2));
        Ok(())
    }

    #[test]
    fn fix_unit_finds_the_red_steps_of_its_rollback() -> R {
        let dir = TestDir::new("fullrun", "fixsteps")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let step = RedStep {
            name: "tests".into(),
            run: "cargo test".into(),
        };
        snapshot_red_steps(
            &mut core,
            "kapel",
            3,
            "m3",
            &["U-1".into()],
            std::slice::from_ref(&step),
        )?;
        record(&mut core, "unit_rolled_back", Some("U-1"), json!({"snapshot": 3}))?;
        record(&mut core, "fix_unit_needed", Some("U-1"), json!({"fix": "U-1-fix"}))?;
        record(&mut core, "unit_rolled_back", Some("U-2"), json!({"snapshot": null}))?;
        record(&mut core, "fix_unit_needed", Some("U-2"), json!({"fix": "U-2-fix"}))?;
        let events = core.events_after(0);
        assert_eq!(
            red_steps_of_fix(events, "kapel", "U-1-fix"),
            std::slice::from_ref(&step)
        );
        assert_eq!(red_steps_of_fix(events, "kapel", "U-1-fix-b"), [step]);
        assert!(red_steps_of_fix(events, "kapel", "U-1-fixes").is_empty());
        assert!(red_steps_of_fix(events, "kapel", "U-9-fix").is_empty());
        assert!(red_steps_of_fix(events, "kapel", "U-2-fix").is_empty());
        Ok(())
    }

    #[test]
    fn plain_red_has_no_steps_and_is_still_open() -> R {
        let dir = TestDir::new("fullrun", "plain")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        snapshot_red(&mut core, "kapel", 1, "m1", &["U-1".into()])?;
        assert!(red_steps(core.events_after(0), "kapel", 1).is_empty());
        let open = fold(&core, "kapel").open_red.and_then(|e| e.data?["number"].as_u64());
        assert_eq!(open, Some(1));
        Ok(())
    }

    #[test]
    fn failed_move_is_no_merge() -> R {
        let dir = TestDir::new("fullrun", "failed")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        merge(&mut core, "U-1", "m0", "m1")?;
        merge(&mut core, "U-2", "m1", "m2")?;
        record(&mut core, "main_move_failed", None, json!({"old": "m1", "new": "m2"}))?;
        assert_eq!(units(&fold(&core, "kapel").merged), ["U-1"]);
        Ok(())
    }

    #[test]
    fn green_updates_last_green_head_and_since_green() -> R {
        let dir = TestDir::new("fullrun", "green")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        merge(&mut core, "U-1", "m0", "m1")?;
        merge(&mut core, "U-2", "m1", "m2")?;
        assert_eq!(since(&fold(&core, "kapel")), ["U-1", "U-2"]);
        snapshot_green(&mut core, "kapel", 1, "m1", &["U-1".into()], false)?;
        let runs = fold(&core, "kapel");
        assert_eq!(runs.last_green_head.as_deref(), Some("m1"));
        assert_eq!(since(&runs), ["U-2"]);
        Ok(())
    }

    #[test]
    fn red_is_open_until_unit_rolled_back_of_its_number() -> R {
        let dir = TestDir::new("fullrun", "red")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        merge(&mut core, "U-1", "m0", "m1")?;
        let number = snapshot_taken(&mut core, "kapel", "m1", &["U-1".into()])?;
        snapshot_red(&mut core, "kapel", number, "m1", &["U-1".into()])?;
        merge(&mut core, "U-2", "m1", "m2")?;
        let open = fold(&core, "kapel").open_red.and_then(|e| e.data?["number"].as_u64());
        assert_eq!(open, Some(number));
        record(&mut core, "unit_rolled_back", Some("U-1"), json!({"snapshot": number}))?;
        assert!(fold(&core, "kapel").open_red.is_none());
        assert_eq!(units(&fold(&core, "kapel").awaiting), ["U-1", "U-2"]);
        Ok(())
    }

    #[test]
    fn three_merges_make_one_snapshot_with_all_three() -> R {
        let dir = TestDir::new("fullrun", "three")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        for (unit, old, new) in [("U-1", "m0", "m1"), ("U-2", "m1", "m2"), ("U-3", "m2", "m3")] {
            merge(&mut core, unit, old, new)?;
        }
        let mut tracker = Tracker::default();
        assert_eq!(take_snapshot(&mut core, "kapel", &mut tracker)?, Some(1));
        assert_eq!(tracker.snapshots.len(), 1);
        let taken = &tracker.snapshots[0];
        assert_eq!((taken.number, taken.head.as_str()), (1, "m3"));
        assert_eq!(taken.merged_units, ["U-1", "U-2", "U-3"]);
        tracker.running = Some(1);
        assert_eq!(take_snapshot(&mut core, "kapel", &mut tracker)?, None);
        Ok(())
    }

    #[test]
    fn no_snapshot_while_a_red_is_open() -> R {
        let dir = TestDir::new("fullrun", "no-snapshot-red")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut tracker = Tracker::default();
        assert_eq!(take_snapshot(&mut core, "kapel", &mut tracker)?, None);
        merge(&mut core, "U-1", "m0", "m1")?;
        snapshot_red(&mut core, "kapel", 1, "m1", &["U-1".into()])?;
        merge(&mut core, "U-2", "m1", "m2")?;
        assert_eq!(take_snapshot(&mut core, "kapel", &mut tracker)?, None);
        assert!(tracker.snapshots.is_empty());
        Ok(())
    }

    #[test]
    fn a_red_of_one_project_leaves_the_other_without_it() -> R {
        let dir = TestDir::new("fullrun", "two-projects")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        for (project, unit) in [("one", "U-1"), ("two", "U-2")] {
            let moved = json!({"units": [unit], "old": "m0", "new": "m1"});
            core.record(draft_in(project, "main_move_started", Role::Program, None, moved))?;
            let merged = json!({"status": UnitStatus::Merged});
            core.record(draft_in(project, STATUS_KIND, Role::Program, Some(unit), merged))?;
        }
        let first = snapshot_taken(&mut core, "one", "m1", &["U-1".into()])?;
        snapshot_red(&mut core, "one", first, "m1", &["U-1".into()])?;
        let other = fold(&core, "two");
        assert!(other.open_red.is_none());
        assert_eq!(
            (units(&other.merged), units(&other.awaiting)),
            (vec!["U-2"], vec!["U-2"])
        );
        let second = take_snapshot(&mut core, "two", &mut Tracker::default())?;
        assert_eq!(second, Some(first + 1));
        snapshot_green(&mut core, "two", first + 1, "m1", &["U-2".into()], false)?;
        let red = fold(&core, "one");
        assert!(red.open_red.is_some() && red.last_green_head.is_none());
        let failed = json!({"old": "m0", "new": "m1"});
        core.record(draft_in("two", "main_move_failed", Role::Program, None, failed))?;
        let rolled = json!({"snapshot": first});
        core.record(draft_in("two", "unit_rolled_back", Role::Program, Some("U-1"), rolled))?;
        let red = fold(&core, "one");
        assert!(red.open_red.is_some());
        assert_eq!(units(&red.merged), ["U-1"]);
        Ok(())
    }
}
