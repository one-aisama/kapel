//! A wait of a line with no device is journaled once per change of its reason (R-068, R-072).

use crate::recover::program_event;
use kapel_core::core::{Core, CoreError};
use kapel_device::waitreason::WaitReason;
use serde_json::json;

/// The reason the line's wait was last noted with, so a wait is not repeated each turn.
#[derive(Debug, Default)]
pub struct LineWait {
    noted: Option<WaitReason>,
}

impl LineWait {
    /// Journals a new or changed wait once; `None` forgets the wait so a later one is recorded again.
    pub fn note(&mut self, core: &mut Core, project: &str, reason: Option<WaitReason>) -> Result<(), CoreError> {
        if let Some(reason) = reason
            && self.noted != Some(reason)
        {
            let mut event = program_event(project, "run_waits", None);
            event.data = Some(json!({"reason": reason.label()}));
            core.record(event)?;
        }
        self.noted = reason;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn open(tag: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-linewait", tag)?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn waits(core: &Core) -> usize {
        core.events_after(0)
            .iter()
            .filter(|r| r.event().kind == "run_waits")
            .count()
    }

    #[test]
    fn the_same_reason_is_journaled_once() -> R {
        let (_dir, mut core) = open("same")?;
        let mut line = LineWait::default();
        for _ in 0..3 {
            line.note(&mut core, "p", Some(WaitReason::NoDevice))?;
        }
        assert_eq!(waits(&core), 1);
        Ok(())
    }

    #[test]
    fn a_changed_reason_gives_a_second_event() -> R {
        let (_dir, mut core) = open("changed")?;
        let mut line = LineWait::default();
        line.note(&mut core, "p", Some(WaitReason::NoDevice))?;
        line.note(&mut core, "p", Some(WaitReason::Busy))?;
        assert_eq!(waits(&core), 2);
        Ok(())
    }

    #[test]
    fn a_cleared_wait_is_recorded_again() -> R {
        let (_dir, mut core) = open("cleared")?;
        let mut line = LineWait::default();
        line.note(&mut core, "p", Some(WaitReason::Busy))?;
        line.note(&mut core, "p", None)?;
        line.note(&mut core, "p", Some(WaitReason::Busy))?;
        assert_eq!(waits(&core), 2);
        Ok(())
    }
}
