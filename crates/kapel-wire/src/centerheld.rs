//! The owner's item for a held case that the center gave up three times (R-014, R-017).

use crate::centercase::{CaseKind, exhausted_cases};
use crate::inbox::record_item;
use kapel_core::core::{Core, CoreError};
use kapel_plan::PlanFile;
use kapel_word::{InboxItem, InboxKind};

/// Records one inbox item for each exhausted case whose item was never recorded; gives how many it recorded.
pub fn record_exhausted_items(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    let mut recorded = 0;
    for case in exhausted_cases(core.events_after(0), project, plan) {
        let id = format!("held-{project}-{}-given-up", case.seq);
        let known = core.events_after(0).iter().map(|r| r.event()).any(|e| {
            e.kind == "inbox_item_added" && e.project == project && e.data.as_ref().is_some_and(|d| d["id"] == id)
        });
        if known {
            continue;
        }
        let title = format!(
            "The center gave up the {} case of {} three times",
            case.kind.name(),
            case.unit
        );
        let mut item = InboxItem::new(&id, project, InboxKind::CenterQuestion, &title, &case.unit)
            .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
        item.options = match case.kind {
            CaseKind::GiveOutRefused | CaseKind::Stuck => {
                ["cut it finer", "defer it", "answer and run it again"].as_slice()
            }
            _ => ["add the safety-net test", "defer the unit"].as_slice(),
        }
        .iter()
        .map(|o| o.to_string())
        .collect();
        if case.kind == CaseKind::Stuck {
            item.waits_unit = Some(case.unit.clone());
        }
        record_item(core, &item)?;
        recorded += 1;
    }
    Ok(recorded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::safetyheld::SAFETY_NET_HELD;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use serde_json::json;

    #[test]
    fn a_case_given_up_three_times_gets_one_item_for_good() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerheld", "three")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = kapel_plan::parse_plan("wave=1\n").map_err(|e| format!("{e:?}"))?;
        let held = draft_in(
            "p",
            SAFETY_NET_HELD,
            Role::Program,
            Some("U-1"),
            json!({"spot": "a.rs"}),
        );
        let seq = core.record(held)?.event().seq;
        for given_up in 0..3 {
            assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 0, "{given_up}");
            let mut event = draft_in("p", "center_gave_up", Role::Program, Some("a.rs"), json!({}));
            event.cause = Some(seq);
            core.record(event)?;
        }
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 1);
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 0);
        let items: Vec<_> = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "inbox_item_added")
            .collect();
        let data = items.first().and_then(|r| r.event().data.clone()).ok_or("no item")?;
        assert_eq!(
            (items.len(), &data["id"]),
            (1, &json!(format!("held-p-{seq}-given-up")))
        );
        assert_eq!(data["subject"], "a.rs");
        Ok(())
    }
}
