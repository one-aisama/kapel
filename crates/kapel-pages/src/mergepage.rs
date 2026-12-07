//! The Merge section of a project: its merge queue, merged units and red head, from the journal (R-107).

use kapel_core::core::Core;
use kapel_journal::state::STATUS_KIND;
use kapel_link::{FullRunState, MergeSection, MergedUnit, QueuedUnit, TakenBy};
use kapel_metrics::kind;
use kapel_model::UnitStatus;
use kapel_wire::fullrun::fold;
use serde_json::Value;
use std::collections::BTreeMap;

/// The queue is in the order of entering it, each unit with the latest block written since; merged is
/// newest first, each with the first green or red full run that took it, and leaves out a unit rolled back since its merge; the red head is that of the project's open red snapshot.
pub fn section(core: &Core, project: &str) -> MergeSection {
    let mut queue: Vec<QueuedUnit> = Vec::new();
    let mut merged: Vec<MergedUnit> = Vec::new();
    // The latest run of each snapshot: a further try replaces the one that gave no result.
    let mut runs: BTreeMap<u64, u64> = BTreeMap::new();
    for rec in core.events_after(0) {
        let event = rec.event();
        if event.project != project {
            continue;
        }
        let field = |key: &str| event.data.as_ref().and_then(|data| data.get(key));
        let Some(unit) = event.unit.as_deref() else {
            let state = match event.kind.as_str() {
                "snapshot_green" => FullRunState::Green,
                "snapshot_red" => FullRunState::Red,
                kind::RUN_QUEUED => {
                    let run = event.run.as_deref().and_then(|run| run.parse().ok());
                    if let (Some(number), Some(run)) = (field("snapshot").and_then(Value::as_u64), run) {
                        runs.insert(number, run);
                    }
                    continue;
                }
                _ => continue,
            };
            let run = field("number")
                .and_then(Value::as_u64)
                .and_then(|n| runs.get(&n).copied());
            let units = field("units").and_then(Value::as_array);
            for done in merged.iter_mut().filter(|done| done.full_run.is_none()) {
                if units.is_some_and(|units| units.iter().any(|u| u.as_str() == Some(&done.unit))) {
                    done.full_run = Some(TakenBy { state, run });
                }
            }
            continue;
        };
        match event.kind.as_str() {
            STATUS_KIND => {
                let status = field("status").and_then(|raw| serde_json::from_value::<UnitStatus>(raw.clone()).ok());
                let Some(status) = status else { continue };
                queue.retain(|waiting| waiting.unit != unit);
                if status == UnitStatus::RolledBack {
                    merged.retain(|done| done.unit != unit);
                }
                if status == UnitStatus::InMergeQueue {
                    queue.push(QueuedUnit {
                        unit: unit.to_string(),
                        since_ms: rec.at_ms(),
                        blocked: None,
                    });
                }
            }
            "merge_blocked" => {
                if let Some(waiting) = queue.iter_mut().find(|waiting| waiting.unit == unit) {
                    waiting.blocked = field("reason").and_then(Value::as_str).map(str::to_string);
                }
            }
            // A withdraw keeps the status; the unit is back only when it enters the queue again (R-134).
            "queue_left" => queue.retain(|waiting| waiting.unit != unit),
            "merged" => merged.push(MergedUnit {
                unit: unit.to_string(),
                at_ms: rec.at_ms(),
                commit: event.commit.clone(),
                full_run: None,
            }),
            _ => {}
        }
    }
    merged.reverse();
    MergeSection {
        queue,
        merged,
        red_head: fold(core, project).open_red.and_then(|red| red.commit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn put(core: &mut Core, project: &str, kind: &str, unit: Option<&str>, more: Value) -> R {
        let mut event = more;
        event["seq"] = 0.into();
        event["kind"] = kind.into();
        event["project"] = project.into();
        event["unit"] = unit.into();
        event["who"] = json!({"role": "program"});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn each_project_is_answered_with_its_own_queue_merges_and_red_head() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-merge-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let queued = json!({"data": {"status": "in_merge_queue"}});
        let blocked = |why: &str| json!({"data": {"reason": why}});
        put(
            &mut core,
            "p",
            "merge_blocked",
            Some("U-2"),
            blocked("before it entered"),
        )?;
        for unit in ["U-3", "U-2", "U-7", "U-1"] {
            put(&mut core, "p", STATUS_KIND, Some(unit), queued.clone())?;
        }
        put(&mut core, "q", STATUS_KIND, Some("U-1"), queued.clone())?;
        put(&mut core, "p", "merge_blocked", Some("U-1"), blocked("first"))?;
        put(&mut core, "p", "merge_blocked", Some("U-1"), blocked("dirty main"))?;
        put(&mut core, "q", "merge_blocked", Some("U-3"), blocked("foreign"))?;
        // U-3 leaves the queue and enters it again: it is last now and its old block is gone.
        put(&mut core, "p", "merge_blocked", Some("U-3"), blocked("old"))?;
        put(
            &mut core,
            "p",
            STATUS_KIND,
            Some("U-3"),
            json!({"data": {"status": "running"}}),
        )?;
        put(&mut core, "p", STATUS_KIND, Some("U-3"), queued)?;
        put(&mut core, "p", "queue_left", Some("U-7"), json!({}))?;
        for (project, unit, commit) in [("p", "U-4", "c4"), ("q", "U-6", "c6"), ("p", "U-5", "c5")] {
            put(&mut core, project, "merged", Some(unit), json!({"commit": commit}))?;
        }
        let red = json!({"commit": "head", "data": {"number": 1, "units": ["U-4"]}});
        put(&mut core, "p", "snapshot_red", None, red)?;
        let (p, q) = (section(&core, "p"), section(&core, "q"));
        let queue: Vec<_> = p
            .queue
            .iter()
            .map(|w| (w.unit.as_str(), w.blocked.as_deref()))
            .collect();
        assert_eq!(queue, [("U-2", None), ("U-1", Some("dirty main")), ("U-3", None)]);
        assert!(p.queue.iter().all(|w| w.since_ms > 0));
        let merged: Vec<_> = p
            .merged
            .iter()
            .map(|m| (m.unit.as_str(), m.commit.as_deref()))
            .collect();
        assert_eq!(merged, [("U-5", Some("c5")), ("U-4", Some("c4"))]);
        assert_eq!(p.red_head.as_deref(), Some("head"));
        let other: Vec<_> = q
            .queue
            .iter()
            .map(|w| (w.unit.as_str(), w.blocked.as_deref()))
            .collect();
        assert_eq!(other, [("U-1", None)]);
        assert_eq!(q.merged.iter().map(|m| m.unit.as_str()).collect::<Vec<_>>(), ["U-6"]);
        assert_eq!(q.red_head, None);
        Ok(())
    }

    #[test]
    fn a_merged_unit_names_the_first_full_run_that_took_it() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-fullrun-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let queued = |run: &str, number: u64| json!({"run": run, "data": {"snapshot": number}});
        let ended = |number: u64, units: &[&str]| json!({"data": {"number": number, "units": units}});
        let taken = |core: &Core| -> Vec<Option<TakenBy>> {
            section(core, "p").merged.into_iter().map(|m| m.full_run).collect()
        };
        let by = |state, run| Some(TakenBy { state, run });
        put(&mut core, "p", "merged", Some("U-1"), json!({}))?;
        put(&mut core, "p", kind::RUN_QUEUED, None, queued("4", 1))?;
        put(&mut core, "p", "full_run_no_result", None, ended(1, &["U-1"]))?;
        put(&mut core, "q", "snapshot_green", None, ended(1, &["U-1"]))?;
        assert_eq!(taken(&core), [None]);
        put(&mut core, "p", kind::RUN_QUEUED, None, queued("5", 1))?;
        put(&mut core, "p", "snapshot_red", None, ended(1, &["U-1"]))?;
        put(&mut core, "p", "merged", Some("U-2"), json!({}))?;
        assert_eq!(taken(&core), [None, by(FullRunState::Red, Some(5))]);
        // A reused green result has no run of its own; U-1 keeps its first result.
        put(&mut core, "p", "snapshot_green", None, ended(2, &["U-1", "U-2"]))?;
        let expected = [by(FullRunState::Green, None), by(FullRunState::Red, Some(5))];
        assert_eq!(taken(&core), expected);
        Ok(())
    }

    #[test]
    fn a_rolled_back_unit_leaves_the_merged_list_until_merged_again() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-rollback-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for (project, unit, commit) in [("p", "U-1", "c1"), ("p", "U-2", "c2"), ("q", "U-1", "q1")] {
            put(&mut core, project, "merged", Some(unit), json!({"commit": commit}))?;
        }
        let rolled = json!({"data": {"status": "rolled_back"}});
        put(&mut core, "p", STATUS_KIND, Some("U-1"), rolled)?;
        let listed = |core: &Core, project: &str| -> Vec<(String, Option<String>)> {
            let merged = section(core, project).merged;
            merged.into_iter().map(|m| (m.unit, m.commit)).collect()
        };
        let entry = |unit: &str, commit: &str| (unit.to_string(), Some(commit.to_string()));
        assert_eq!(listed(&core, "p"), [entry("U-2", "c2")]);
        assert_eq!(listed(&core, "q"), [entry("U-1", "q1")]);
        put(&mut core, "p", "merged", Some("U-1"), json!({"commit": "c3"}))?;
        assert_eq!(listed(&core, "p"), [entry("U-1", "c3"), entry("U-2", "c2")]);
        Ok(())
    }
}
