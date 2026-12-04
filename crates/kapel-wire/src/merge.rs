//! Merge outcomes recorded in the journal.

use crate::base::draft_in;
use crate::gateresult::LOCAL_DEVICE;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Event;
use kapel_merge::queue::{Admitted, Entry, Failed};
use kapel_model::Role;
use serde_json::{Value, json};
use std::collections::HashMap;

fn entry_event(project: &str, kind: &str, entry: &Entry, data: Value) -> Event {
    let mut event = draft_in(project, kind, Role::Program, Some(&entry.unit), data);
    event.commit = Some(entry.change.clone());
    event
}

/// The `merged` event of one entry; the merge runs on the device Kapel itself runs on (R-100).
fn merged_event(project: &str, entry: &Entry, data: Value) -> Event {
    let mut event = entry_event(project, "merged", entry, data);
    event.device = Some(LOCAL_DEVICE.to_owned());
    event
}

/// One `merged` event per admitted entry, in merge order (R-075).
pub fn merged_events(project: &str, adm: &Admitted) -> Vec<Event> {
    adm.merged.iter().map(|e| merged_event(project, e, json!({}))).collect()
}

/// The `merge_failed` event of a red check: the counter step and the units to re-check (R-075).
pub fn failed_event(project: &str, f: &Failed) -> Event {
    let recheck: Vec<&str> = f.recheck.iter().map(|e| e.unit.as_str()).collect();
    entry_event(
        project,
        "merge_failed",
        &f.removed,
        json!({"counter_delta": f.counter_delta, "recheck": recheck}),
    )
}

/// Like `merged_events`, plus `started_by` for units whose starting session is known (R-016).
pub fn merged_events_by(project: &str, adm: &Admitted, starters: &HashMap<String, String>) -> Vec<Event> {
    adm.merged
        .iter()
        .map(|e| {
            let data = match starters.get(&e.unit) {
                Some(s) => json!({"started_by": s}),
                None => json!({}),
            };
            merged_event(project, e, data)
        })
        .collect()
}

/// Like `failed_event`, plus `started_by` of the removed unit when known (R-016).
pub fn failed_event_by(project: &str, f: &Failed, starters: &HashMap<String, String>) -> Event {
    let mut event = failed_event(project, f);
    if let (Some(s), Some(Value::Object(data))) = (starters.get(&f.removed.unit), event.data.as_mut()) {
        data.insert("started_by".into(), json!(s));
    }
    event
}

/// Appends the merged events; an empty admission records nothing.
pub fn record_merge(core: &mut Core, project: &str, adm: &Admitted) -> Result<(), CoreError> {
    merged_events(project, adm)
        .into_iter()
        .try_for_each(|e| core.record(e).map(drop))
}

/// Appends the merge_failed event.
pub fn record_failure(core: &mut Core, project: &str, f: &Failed) -> Result<(), CoreError> {
    core.record(failed_event(project, f)).map(drop)
}

/// Appends the merged events with `started_by` where known.
pub fn record_merge_by(
    core: &mut Core,
    project: &str,
    adm: &Admitted,
    starters: &HashMap<String, String>,
) -> Result<(), CoreError> {
    merged_events_by(project, adm, starters)
        .into_iter()
        .try_for_each(|e| core.record(e).map(drop))
}

/// Appends the merge_failed event with `started_by` where known.
pub fn record_failure_by(
    core: &mut Core,
    project: &str,
    f: &Failed,
    starters: &HashMap<String, String>,
) -> Result<(), CoreError> {
    core.record(failed_event_by(project, f, starters)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mergetestmap::FreshMapTree;
    use crate::testdir::TestDir;
    use kapel_merge::mapqueue::admit_fresh_map;
    use kapel_merge::queue::{Check, Queue};

    fn queue() -> Queue {
        let mut q = Queue::new("m0");
        for i in 1..=3 {
            let entry = Entry {
                unit: format!("U-{i}"),
                change: format!("c{i}"),
            };
            assert!(q.push(entry).is_ok());
        }
        q
    }

    fn check() -> Check {
        Check {
            base: "m0".into(),
            stack: vec!["c1".into(), "c2".into(), "c3".into()],
        }
    }

    fn core(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("merge", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn green_stack_records_one_merged_event_per_unit_in_order() -> Result<(), CoreError> {
        let (_dir, mut core) = core("green")?;
        let adm = admit_fresh_map(&mut queue(), &check(), true, &FreshMapTree).map_err(|_| CoreError::SeqExhausted)?;
        record_merge(&mut core, "p", &adm)?;
        let got: Vec<_> = core
            .events_after(1)
            .iter()
            .map(|r| (r.event().kind.clone(), r.event().unit.clone(), r.event().commit.clone()))
            .collect();
        let want: Vec<_> = (1..=3)
            .map(|i| ("merged".to_string(), Some(format!("U-{i}")), Some(format!("c{i}"))))
            .collect();
        assert_eq!(got, want);
        let mut written = core.events_after(1).iter();
        assert!(written.all(|r| r.event().device.as_deref() == Some("local")));
        Ok(())
    }

    #[test]
    fn red_check_with_culprit_records_counter_and_recheck() -> Result<(), CoreError> {
        let (_dir, mut core) = core("red")?;
        let f = queue().fail(&check(), "c2").map_err(|_| CoreError::SeqExhausted)?;
        record_failure(&mut core, "p", &f)?;
        let last = core.events_after(1).last().map(|r| r.event().clone());
        let event = last.ok_or(CoreError::SeqExhausted)?;
        assert_eq!(
            (event.kind.as_str(), event.unit.as_deref()),
            ("merge_failed", Some("U-2"))
        );
        assert_eq!(event.data, Some(json!({"counter_delta": 1, "recheck": ["U-1", "U-3"]})));
        Ok(())
    }

    #[test]
    fn empty_admission_records_nothing() -> Result<(), CoreError> {
        let (_dir, mut core) = core("empty")?;
        let adm = admit_fresh_map(&mut queue(), &check(), false, &FreshMapTree).map_err(|_| CoreError::SeqExhausted)?;
        record_merge(&mut core, "p", &adm)?;
        let n = core.events_after(1).len();
        assert_eq!(n, 0);
        Ok(())
    }

    fn starters() -> HashMap<String, String> {
        HashMap::from([("U-1".to_string(), "s-a".to_string())])
    }

    #[test]
    fn merged_event_carries_started_by_only_for_known_starter() -> Result<(), CoreError> {
        let adm = admit_fresh_map(&mut queue(), &check(), true, &FreshMapTree).map_err(|_| CoreError::SeqExhausted)?;
        let got: Vec<_> = merged_events_by("p", &adm, &starters())
            .into_iter()
            .map(|e| e.data)
            .collect();
        let mut events = merged_events_by("p", &adm, &starters()).into_iter();
        assert!(events.all(|e| e.device.as_deref() == Some("local")));
        assert_eq!(got[0], Some(json!({"started_by": "s-a"})));
        assert_eq!(got[1], Some(json!({})));
        Ok(())
    }

    #[test]
    fn failure_event_keeps_counter_and_recheck_and_adds_started_by() -> Result<(), CoreError> {
        let f = queue().fail(&check(), "c1").map_err(|_| CoreError::SeqExhausted)?;
        let event = failed_event_by("p", &f, &starters());
        assert_eq!(
            event.data,
            Some(json!({"counter_delta": 1, "recheck": ["U-2", "U-3"], "started_by": "s-a"}))
        );
        Ok(())
    }

    #[test]
    fn record_by_appends_events_with_started_by() -> Result<(), CoreError> {
        let (_dir, mut core) = core("by")?;
        let adm = admit_fresh_map(&mut queue(), &check(), true, &FreshMapTree).map_err(|_| CoreError::SeqExhausted)?;
        record_merge_by(&mut core, "p", &adm, &starters())?;
        let f = queue().fail(&check(), "c1").map_err(|_| CoreError::SeqExhausted)?;
        record_failure_by(&mut core, "p", &f, &starters())?;
        let n = core.events_after(1).len();
        assert_eq!(n, 4);
        Ok(())
    }
}
