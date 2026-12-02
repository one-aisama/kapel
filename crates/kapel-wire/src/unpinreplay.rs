//! Journaled unpins are replayed onto a run list the caller built (R-137, R-099).

use kapel_journal::Recorded;
use kapel_runs::list::RunList;
use kapel_runs::run::RunId;

/// R-137, R-099: releases, in journal order, the run of each `run_unpinned` event and returns the ids that changed.
/// The journal keeps no run requirements, so the caller builds `list`. Events of other kinds, or without an
/// unsigned `run` number, are skipped.
pub fn replay_unpinned(list: &mut RunList, events: &[Recorded]) -> Vec<RunId> {
    events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "run_unpinned")
        .filter_map(|e| e.data.as_ref()?.get("run")?.as_u64())
        .map(RunId)
        .filter(|id| list.release_run(*id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::devicewithdraw::withdraw_device;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_device::{Pool, parse_devices};
    use kapel_model::Role;
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Runs 1 to 3 wait; 1 and 3 are pinned to `a`, 2 to `b`.
    fn waiting() -> RunList {
        let mut list = RunList::default();
        for (id, pin) in [(1, "a"), (2, "b"), (3, "a")] {
            list.enqueue(Run {
                id: RunId(id),
                project: ProjectId("p".to_owned()),
                kind: RunKind::Short,
                requirements: Requirements {
                    device: Some(pin.to_owned()),
                    ..Requirements::default()
                },
                enqueued_at: id,
            });
        }
        list
    }

    #[test]
    fn a_replayed_withdrawal_gives_the_live_runs() -> R {
        let dir = TestDir::new("unpinreplay", "withdrawal")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = "[[device]]\nid = \"a\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                    env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                    [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n";
        let card = parse_devices(text).map_err(|e| e.to_string())?.remove(0);
        let a = card.id.clone();
        let mut pool = Pool::new();
        pool.add(card, 10).map_err(|e| format!("{e:?}"))?;
        let mut live = waiting();
        withdraw_device(&mut core, &mut pool, &mut live, &a)?;
        let mut rebuilt = waiting();
        let changed = replay_unpinned(&mut rebuilt, core.events_after(0));
        assert_eq!(changed, [RunId(1), RunId(3)]);
        assert_eq!(rebuilt.runs(), live.runs());
        Ok(())
    }

    #[test]
    fn malformed_and_foreign_events_change_nothing() -> R {
        let dir = TestDir::new("unpinreplay", "skipped")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (kind, data) in [
            ("run_unpinned", json!({"run": "1"})),
            ("run_unpinned", json!({"run": -1})),
            ("run_unpinned", json!({})),
            ("run_finished", json!({"run": 1})),
        ] {
            core.record(draft_in("kapel", kind, Role::Program, None, data))?;
        }
        let mut list = waiting();
        assert!(replay_unpinned(&mut list, core.events_after(0)).is_empty());
        assert_eq!(list.runs(), waiting().runs());
        Ok(())
    }
}
