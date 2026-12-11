//! An open center question whose named plan item or unit has since finished is withdrawn.

use crate::centerplan::with_cuts;
use crate::inbox::{record_withdrawal, waiting_from_events};
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::UnitStatus;
use kapel_plan::PlanFile;
use serde::Deserialize;

const REASON: &str = "a unit or item named in the question has finished since it was written";

/// Withdraws the project's open `center-` items whose title names a unit or plan item, other than the item's
/// own subject and unit, that finished after the item was added; gives how many were withdrawn.
pub fn withdraw_stale_items(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    let events = core.events_after(0);
    let view = with_cuts(plan, events, project);
    // The seq of the move that closed the unit; none while it is open. A cut unit is not in the view.
    let finished_at = |unit: &str| {
        let ours = events.iter().map(Recorded::event).filter(|e| e.project == project);
        let moves = ours.filter(|e| e.kind == "status" && e.unit.as_deref() == Some(unit));
        moves.fold(None, |since, e| {
            use UnitStatus::{Done, Dropped, Merged};
            let status = e
                .data
                .as_ref()
                .and_then(|d| UnitStatus::deserialize(d.get("status")?).ok());
            match status {
                Some(Merged | Done | Dropped) => since.or(Some(e.seq)),
                Some(_) => None,
                None => since,
            }
        })
    };
    let named_finished = |word: &str| {
        if view.units.iter().any(|u| u.id == word) {
            return finished_at(word);
        }
        view.items.iter().find(|i| i.id == word)?;
        let units = view.units.iter().filter(|u| u.item == word);
        let moves: Option<Vec<u64>> = units.map(|u| finished_at(&u.id)).collect();
        moves?.into_iter().max()
    };
    let mut stale = Vec::new();
    for item in waiting_from_events(events) {
        let kinds = ["plan_item_change", "view_question", "center_question"];
        if item.project != project || !item.id.starts_with("center-") || !kinds.contains(&item.kind.as_str()) {
            continue;
        }
        let mut added = events.iter().rev().map(|r| r.event());
        let added = added.find(|e| {
            e.project == project
                && e.kind == "inbox_item_added"
                && e.data.as_ref().is_some_and(|d| d["id"] == item.id.as_str())
        });
        let Some(added) = added else {
            continue;
        };
        let subject = added.data.as_ref().and_then(|d| d.get("subject")?.as_str());
        let mut words = item.title.split(|c: char| !c.is_alphanumeric() && c != '-');
        let other = |w: &str| Some(w) != subject && Some(w) != item.waits_unit.as_deref();
        if words.any(|w| other(w) && named_finished(w).is_some_and(|at| at > added.seq)) {
            stale.push(item.id);
        }
    }
    for id in &stale {
        record_withdrawal(core, project, id, REASON)?;
    }
    Ok(stale.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use kapel_plan::{MoveProof, parse_plan};
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1
[[item]]
id='P-008'
title='t'
wave=1
[[item]]
id='fix-view-2'
title='t'
wave=1
[[unit]]
id='U-008'
item='P-008'
title='t'
files=[]
size=1
what='w'
[[unit]]
id='fix-view-2-1-3'
item='fix-view-2'
title='t'
files=[]
size=1
what='w'
[[unit]]
id='U-009'
item='fix-view-2'
title='t'
files=[]
size=1
what='w'
";

    fn merge(core: &mut Core, unit: &str) -> R {
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        use UnitStatus::{AtGate, InList, InMergeQueue, Merged, Running};
        for to in [InList, Running, AtGate, InMergeQueue, Merged] {
            record_move_in(core, "web", unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        Ok(())
    }

    /// A journal with one open item of subject `subject` on unit `unit`.
    fn open_item(name: &str, unit: &str, subject: &str, title: &str) -> R<(TestDir, Core, PlanFile)> {
        let dir = TestDir::new("centerstale", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"id": "center-1", "project": "web", "kind": "plan_item_change",
            "title": title, "subject": subject});
        let unit = Some(unit);
        core.record(draft_in("web", "inbox_item_added", Role::Program, unit, data))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, plan))
    }

    #[test]
    fn an_item_naming_a_finished_plan_item_is_withdrawn_once() -> R {
        let title = "Wait for plan item P-008, still open";
        let (_dir, mut core, plan) = open_item("finished", "fix-view-2-1-3", "fix-view-2", title)?;
        merge(&mut core, "U-008")?;
        assert_eq!(withdraw_stale_items(&mut core, "web", &plan)?, 1);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        assert_eq!(withdraw_stale_items(&mut core, "web", &plan)?, 0);
        Ok(())
    }

    #[test]
    fn an_item_naming_only_an_unfinished_unit_or_its_own_subject_is_kept() -> R {
        let rows = [
            ("unfinished", "fix-view-2", "Wait for unit U-009, still open"),
            ("subject", "P-008", "Drop plan item P-008?"),
        ];
        for (name, subject, title) in rows {
            let (_dir, mut core, plan) = open_item(name, "fix-view-2-1-3", subject, title)?;
            merge(&mut core, "U-008")?;
            assert_eq!(withdraw_stale_items(&mut core, "web", &plan)?, 0, "{name}");
            assert_eq!(waiting_from_events(core.events_after(0)).len(), 1, "{name}");
        }
        Ok(())
    }

    #[test]
    fn an_item_naming_a_unit_merged_before_it_was_written_is_kept() -> R {
        let (_dir, mut core, plan) = open_item("before", "fix-view-2-1-3", "fix-view-2", "No name")?;
        merge(&mut core, "U-008")?;
        let data = json!({"id": "center-2", "project": "web", "kind": "center_question",
            "title": "As after U-008 of P-008, which way?", "subject": "fix-view-2"});
        core.record(draft_in("web", "inbox_item_added", Role::Program, None, data))?;
        assert_eq!(withdraw_stale_items(&mut core, "web", &plan)?, 0);
        Ok(())
    }

    #[test]
    fn an_item_naming_its_cut_parent_is_kept() -> R {
        let title = "Does the part still need what U-009 asked?";
        let (_dir, mut core, plan) = open_item("cut", "U-009-1", "fix-view-2", title)?;
        let part = json!({"title": "t", "what": "w", "files": [], "size": 1, "check": "c"});
        let data = json!({"outcome": "cut", "ids": ["U-009-1"], "parts": [part]});
        core.record(draft_in("web", "center_decision", Role::Center, Some("U-009"), data))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Dropped] {
            record_move_in(&mut core, "web", "U-009", to, Role::Center, &proof).map_err(|e| format!("{e:?}"))?;
        }
        assert_eq!(withdraw_stale_items(&mut core, "web", &plan)?, 0);
        Ok(())
    }
}
