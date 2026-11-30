//! A wait for a run slot is a list entry with a threshold (R-072).

use std::collections::HashSet;

use crate::run::RunId;

/// One run waiting for a slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotWait {
    pub run: RunId,
    pub since: u64,
    pub threshold_secs: u64,
    pub action: String,
}

/// Answer to a slot request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotAnswer {
    Granted,
    Waiting,
}

/// An action whose wait exceeded its threshold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueAction {
    pub run: RunId,
    pub action: String,
}

/// Waiting entries; a due action is reported once per entry.
#[derive(Debug, Default)]
pub struct SlotWaits {
    entries: Vec<SlotWait>,
    reported: HashSet<RunId>,
}

impl SlotWaits {
    pub fn new() -> Self {
        Self::default()
    }

    /// Grants a free slot; otherwise records one entry per run.
    pub fn request(
        &mut self,
        run: RunId,
        free_slots: usize,
        now: u64,
        threshold_secs: u64,
        action: &str,
    ) -> SlotAnswer {
        if free_slots > 0 {
            return SlotAnswer::Granted;
        }
        if !self.entries.iter().any(|e| e.run == run) {
            self.entries.push(SlotWait {
                run,
                since: now,
                threshold_secs,
                action: action.to_string(),
            });
        }
        SlotAnswer::Waiting
    }

    /// Entries waiting longer than their threshold, each reported once.
    pub fn poll(&mut self, now: u64) -> Vec<DueAction> {
        let mut due = Vec::new();
        for e in &self.entries {
            if now.saturating_sub(e.since) > e.threshold_secs && self.reported.insert(e.run) {
                due.push(DueAction {
                    run: e.run,
                    action: e.action.clone(),
                });
            }
        }
        due
    }

    /// Removes the entry of a run.
    pub fn release(&mut self, run: RunId) {
        self.entries.retain(|e| e.run != run);
        self.reported.remove(&run);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_free_slot_becomes_entry() {
        let mut w = SlotWaits::new();
        assert_eq!(w.request(RunId(1), 0, 10, 60, "ask"), SlotAnswer::Waiting);
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn repeated_request_keeps_one_entry() {
        let mut w = SlotWaits::new();
        w.request(RunId(1), 0, 10, 60, "ask");
        assert_eq!(w.request(RunId(1), 0, 20, 60, "ask"), SlotAnswer::Waiting);
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn poll_reports_after_threshold_once() {
        let mut w = SlotWaits::new();
        w.request(RunId(1), 0, 10, 60, "ask");
        assert!(w.poll(70).is_empty());
        let due = w.poll(71);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].action, "ask");
        assert!(w.poll(500).is_empty());
        w.release(RunId(1));
        assert!(w.is_empty());
    }

    #[test]
    fn free_slot_stores_nothing() {
        let mut w = SlotWaits::new();
        assert_eq!(w.request(RunId(1), 1, 10, 60, "ask"), SlotAnswer::Granted);
        assert!(w.is_empty());
    }
}
