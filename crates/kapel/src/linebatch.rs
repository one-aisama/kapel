//! The events of the session lines drained in one turn, journaled in one batch (R-010, R-098, R-099).

use kapel_core::core::{Core, CoreError};
use kapel_journal::Event;

/// Events that wait for one journal write.
#[derive(Default)]
pub(crate) struct LineBatch {
    events: Vec<Event>,
}

impl LineBatch {
    pub(crate) fn push(&mut self, event: Event) {
        self.events.push(event);
    }

    /// Records the waiting events in order with one write and one sync; without any, writes nothing.
    /// A failed write is only printed, the fault stays set in the core.
    pub(crate) fn flush(&mut self, core: &mut Core) {
        if self.events.is_empty() {
            return;
        }
        let events = std::mem::take(&mut self.events);
        let count = events.len();
        let written = core.batch(|core| events.into_iter().try_for_each(|event| core.record(event).map(drop)));
        if let Err::<(), CoreError>(error) = written {
            eprintln!("kapel: {count} events are not recorded: {error}");
        }
    }
}
