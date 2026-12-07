//! The owner's "did not help" mark on a check trigger from the client link (R-089, R-097).

use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::Done;
use kapel_model::Role;
use kapel_wire::helpwire::{HelpError, mark_not_helped};

/// Records the mark with its reason; it goes into the journal and the metrics, not into the inbox.
pub fn mark(core: &mut Core, project: &str, check: &str, reason: &str) -> Result<Done, Refusal> {
    mark_not_helped(core, project, check, reason, Role::Owner, None).map_err(|error| match error {
        HelpError::Journal(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    })?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

#[cfg(test)]
mod tests {
    use super::mark;
    use crate::notices::notifications;
    use kapel_core::core::Core;
    use kapel_core::pages::Refusal;
    use kapel_metrics::{MetricValue, check_counts, did_not_help_share};
    use kapel_model::Role;
    use kapel_wire::helpwire::record_trigger;

    #[test]
    fn a_mark_is_journaled_without_an_inbox_item_and_counted_and_a_refusal_records_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-helpact-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let before = core.events_after(0).len();
        assert!(matches!(
            mark(&mut core, "shop", "lint", "noise"),
            Err(Refusal::Refused(_))
        ));
        record_trigger(&mut core, "shop", "lint")?;
        assert!(matches!(
            mark(&mut core, "shop", "lint", "  "),
            Err(Refusal::Refused(why)) if why == "a mark needs a reason"
        ));
        assert_eq!(core.events_after(0).len(), before + 1);

        let items = notifications(core.events_after(0), 0).len();
        let done = mark(&mut core, "shop", "lint", "a false alarm").map_err(|e| format!("{e:?}"))?;
        let last = core.events_after(0).last().ok_or("no event")?.event().clone();
        assert_eq!(done.seq, Some(last.seq));
        assert_eq!(last.kind, "check_marked");
        assert_eq!(last.who.role, Role::Owner);
        assert_eq!(
            last.data.as_ref().and_then(|d| d["reason"].as_str()),
            Some("a false alarm")
        );
        assert_eq!(notifications(core.events_after(0), 0).len(), items);
        let share = did_not_help_share(&check_counts(core.events_after(0)));
        assert_eq!(share["lint"], MetricValue::Share { part: 1, whole: 1 });
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
