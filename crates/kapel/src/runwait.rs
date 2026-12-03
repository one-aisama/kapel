//! A wait of a queued run is journaled once with its reason, and the owner is asked for a missing device (R-068, R-072, R-017).

use crate::recover::program_event;
use kapel_core::core::{Core, CoreError};
use kapel_device::waitreason::WaitReason;
use kapel_runs::run::{Requirements, RunId};
use kapel_wire::inbox::{record_item, waiting_from_events};
use kapel_word::{Inbox, InboxItem, InboxKind};
use serde_json::json;
use std::collections::BTreeMap;

/// The reason each waiting run was last noted with, so a wait is not repeated each turn.
#[derive(Debug, Default)]
pub struct Waits {
    noted: BTreeMap<RunId, WaitReason>,
}

impl Waits {
    /// Journals a new or changed wait once; a run with no device for its need also asks the owner.
    #[allow(
        clippy::too_many_arguments,
        reason = "the wait event and the question need all of them"
    )]
    pub fn note(
        &mut self,
        core: &mut Core,
        inbox: &mut Inbox,
        project: &str,
        run: RunId,
        unit: &str,
        reason: WaitReason,
        need: Option<&Requirements>,
    ) -> Result<(), CoreError> {
        if self.noted.get(&run) == Some(&reason) {
            return Ok(());
        }
        let mut event = program_event(project, "run_waits", Some(unit));
        event.run = Some(run.0.to_string());
        event.data = Some(json!({"reason": reason.label()}));
        core.record(event)?;
        self.noted.insert(run, reason);
        let id = format!("device-for-run-{}", run.0);
        let asked = waiting_from_events(core.events_after(0)).iter().any(|w| w.id == id);
        if let (WaitReason::NoDevice, Some(need), false) = (reason, need, asked) {
            let os = need.os.map_or("any".to_owned(), |os| format!("{os:?}"));
            let programs = need.programs.join(", ");
            let text = format!(
                "A device is needed for run {}: OS {os}, programs [{programs}], memory {} MB",
                run.0, need.min_memory_mb
            );
            if let Ok(item) = InboxItem::new(&id, project, InboxKind::DeviceNeeded, &text, unit)
                && inbox.add(item).is_ok()
                && let Some(item) = inbox.open_items().into_iter().find(|i| i.id == id)
            {
                record_item(core, item)?;
            }
        }
        Ok(())
    }

    /// Forgets the run when it started, so a later wait is recorded again.
    pub fn cleared(&mut self, run: RunId) {
        self.noted.remove(&run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_runs::run::Os;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn open(tag: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-runwait", tag)?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn count(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    fn windows() -> Requirements {
        Requirements {
            os: Some(Os::Windows),
            ..Requirements::default()
        }
    }

    #[test]
    fn busy_writes_one_event_however_often_noted() -> R {
        let (_dir, mut core) = open("busy")?;
        let (mut inbox, mut waits) = (Inbox::default(), Waits::default());
        for _ in 0..3 {
            waits.note(&mut core, &mut inbox, "p", RunId(1), "U-1", WaitReason::Busy, None)?;
        }
        assert_eq!((count(&core, "run_waits"), inbox.open_count()), (1, 0));
        Ok(())
    }

    #[test]
    fn no_device_writes_the_event_and_one_item_naming_the_os() -> R {
        let (_dir, mut core) = open("nodev")?;
        let (mut inbox, mut waits) = (Inbox::default(), Waits::default());
        let need = windows();
        for _ in 0..2 {
            waits.note(
                &mut core,
                &mut inbox,
                "p",
                RunId(2),
                "U-1",
                WaitReason::NoDevice,
                Some(&need),
            )?;
        }
        let items = inbox.open_items();
        assert_eq!((count(&core, "run_waits"), items.len()), (1, 1));
        assert_eq!(items[0].id, "device-for-run-2");
        assert!(items[0].title.contains("Windows"));
        Ok(())
    }

    #[test]
    fn a_restart_does_not_raise_the_item_twice() -> R {
        let (_dir, mut core) = open("restart")?;
        let need = windows();
        let first = (&mut Waits::default(), &mut Inbox::default());
        first.0.note(
            &mut core,
            first.1,
            "p",
            RunId(3),
            "U-1",
            WaitReason::NoDevice,
            Some(&need),
        )?;
        let (mut waits, mut inbox) = (Waits::default(), Inbox::default());
        waits.note(
            &mut core,
            &mut inbox,
            "p",
            RunId(3),
            "U-1",
            WaitReason::NoDevice,
            Some(&need),
        )?;
        assert_eq!(count(&core, "inbox_item_added"), 1);
        assert_eq!(inbox.open_count(), 0);
        Ok(())
    }

    #[test]
    fn cleared_lets_a_new_wait_be_recorded() -> R {
        let (_dir, mut core) = open("cleared")?;
        let (mut inbox, mut waits) = (Inbox::default(), Waits::default());
        waits.note(&mut core, &mut inbox, "p", RunId(4), "U-1", WaitReason::Busy, None)?;
        waits.cleared(RunId(4));
        waits.note(&mut core, &mut inbox, "p", RunId(4), "U-1", WaitReason::Busy, None)?;
        assert_eq!(count(&core, "run_waits"), 2);
        Ok(())
    }
}
