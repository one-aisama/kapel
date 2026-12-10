//! A part skips its folds while the journal has not moved since it last finished (R-010).

use kapel_core::core::Core;
use std::time::{Duration, Instant};

/// What a part saw when it last finished: the journal's last seq combined with its own key, and when.
#[derive(Debug, Default)]
pub struct Quiet {
    seen: Option<(u64, u64, Instant)>,
}

fn last_seq(core: &Core) -> u64 {
    core.events_after(0).last().map_or(0, |r| r.event().seq)
}

impl Quiet {
    /// True when the part never finished, the journal or `extra` moved since `done`, or `cap` has passed.
    pub fn due(&self, core: &Core, extra: u64, cap: Duration) -> bool {
        match self.seen {
            None => true,
            Some((seq, key, at)) => seq != last_seq(core) || key != extra || at.elapsed() >= cap,
        }
    }

    /// Stores the journal's last seq (so the part's own writes count as seen), `extra` and the time.
    pub fn done(&mut self, core: &Core, extra: u64) {
        self.seen = Some((last_seq(core), extra, Instant::now()));
    }

    /// Makes the part due at its next turn.
    pub fn reset(&mut self) {
        self.seen = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use serde_json::json;

    const LONG: Duration = Duration::from_secs(3600);

    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-quiet", name)?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn due_at_first_then_quiet_after_done() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, core) = open("first")?;
        let mut quiet = Quiet::default();
        assert!(quiet.due(&core, 0, LONG));
        quiet.done(&core, 0);
        assert!(!quiet.due(&core, 0, LONG));
        Ok(())
    }

    #[test]
    fn due_after_a_record_but_not_after_a_record_made_before_done() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("record")?;
        let mut quiet = Quiet::default();
        core.record_owner_command("go", &json!({}))?;
        quiet.done(&core, 0);
        assert!(!quiet.due(&core, 0, LONG));
        core.record_owner_command("go", &json!({}))?;
        assert!(quiet.due(&core, 0, LONG));
        Ok(())
    }

    #[test]
    fn due_after_the_cap() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, core) = open("cap")?;
        let mut quiet = Quiet::default();
        quiet.done(&core, 0);
        std::thread::sleep(Duration::from_millis(5));
        assert!(quiet.due(&core, 0, Duration::from_millis(1)));
        Ok(())
    }

    #[test]
    fn due_when_extra_differs() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, core) = open("extra")?;
        let mut quiet = Quiet::default();
        quiet.done(&core, 1);
        assert!(quiet.due(&core, 2, LONG));
        Ok(())
    }

    #[test]
    fn reset_makes_it_due() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, core) = open("reset")?;
        let mut quiet = Quiet::default();
        quiet.done(&core, 0);
        quiet.reset();
        assert!(quiet.due(&core, 0, LONG));
        Ok(())
    }
}
