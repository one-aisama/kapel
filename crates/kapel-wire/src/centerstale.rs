//! An open center question whose named plan item or unit has since finished is withdrawn.

use crate::centerplan::with_cuts;
use crate::inbox::{record_withdrawal, waiting_from_events};
use kapel_core::core::{Core, CoreError};
use kapel_journal::State;
use kapel_model::UnitStatus;
use kapel_plan::PlanFile;

const REASON: &str = "a unit or item named in the question has finished since it was written";

/// Withdraws the project's open `center-` items whose title names a finished unit or plan item other than the
/// item's own subject and unit; gives how many were withdrawn.
pub fn withdraw_stale_items(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    let events = core.events_after(0);
    let view = with_cuts(plan, events, project);
    let state = State::from_events(events);
    let finished = |unit: &str| {
        let closed = [UnitStatus::Merged, UnitStatus::Done, UnitStatus::Dropped];
        state.status_in(project, unit).is_some_and(|s| closed.contains(&s))
    };
    let named_finished = |word: &str| {
        if view.units.iter().any(|u| u.id == word) {
            return finished(word);
        }
        let mut units = view.units.iter().filter(|u| u.item == word).peekable();
        view.items.iter().any(|i| i.id == word) && units.peek().is_some() && units.all(|u| finished(&u.id))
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
        let subject = added.and_then(|e| e.data.as_ref()?.get("subject")?.as_str());
        let mut words = item.title.split(|c: char| !c.is_alphanumeric() && c != '-');
        let other = |w: &str| Some(w) != subject && Some(w) != item.waits_unit.as_deref();
        if words.any(|w| other(w) && named_finished(w)) {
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

    /// A journal with U-008 merged and one open item of subject `subject` on unit fix-view-2-1-3.
    fn open_item(name: &str, subject: &str, title: &str) -> R<(TestDir, Core, PlanFile)> {
        let dir = TestDir::new("centerstale", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        use UnitStatus::{AtGate, InList, InMergeQueue, Merged, Running};
        for to in [InList, Running, AtGate, InMergeQueue, Merged] {
            record_move_in(&mut core, "web", "U-008", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let data = json!({"id": "center-1", "project": "web", "kind": "plan_item_change",
            "title": title, "subject": subject});
        let unit = Some("fix-view-2-1-3");
        core.record(draft_in("web", "inbox_item_added", Role::Program, unit, data))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, plan))
    }

    #[test]
    fn an_item_naming_a_finished_plan_item_is_withdrawn_once() -> R {
        let title = "Wait for plan item P-008, still open";
        let (_dir, mut core, plan) = open_item("finished", "fix-view-2", title)?;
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
            let (_dir, mut core, plan) = open_item(name, subject, title)?;
            assert_eq!(withdraw_stale_items(&mut core, "web", &plan)?, 0, "{name}");
            assert_eq!(waiting_from_events(core.events_after(0)).len(), 1, "{name}");
        }
        Ok(())
    }
}
