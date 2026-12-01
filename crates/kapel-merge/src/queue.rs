//! Merge queue logic: admission of a checked change stack on the fresh main branch.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub unit: String,
    pub change: String,
}

/// A joint check: the main branch head it ran on and the change ids checked together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub base: String,
    pub stack: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdmitError {
    StaleBase,
    NotPrefix,
    Stopped,
    Duplicate,
    NotInStack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admitted {
    pub merged: Vec<Entry>,
}

/// Result of a red check: the removed entry and the rest that must be re-checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub removed: Entry,
    pub recheck: Vec<Entry>,
    pub counter_delta: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queue {
    pub entries: Vec<Entry>,
    pub head: String,
    pub stopped: bool,
}

impl Queue {
    pub fn new(head: &str) -> Self {
        Self {
            entries: Vec::new(),
            head: head.to_string(),
            stopped: false,
        }
    }

    /// Append an entry; a duplicate unit or change is refused.
    pub fn push(&mut self, entry: Entry) -> Result<(), AdmitError> {
        if self
            .entries
            .iter()
            .any(|e| e.unit == entry.unit || e.change == entry.change)
        {
            return Err(AdmitError::Duplicate);
        }
        self.entries.push(entry);
        Ok(())
    }

    /// The first `size` entries.
    pub fn window(&self, size: usize) -> Vec<Entry> {
        self.entries.iter().take(size).cloned().collect()
    }

    fn validate(&self, check: &Check) -> Result<(), AdmitError> {
        if self.stopped {
            return Err(AdmitError::Stopped);
        }
        if check.base != self.head {
            return Err(AdmitError::StaleBase);
        }
        let n = check.stack.len();
        let prefix =
            n > 0 && n <= self.entries.len() && self.entries.iter().zip(&check.stack).all(|(e, c)| &e.change == c);
        if !prefix {
            return Err(AdmitError::NotPrefix);
        }
        Ok(())
    }

    /// Admit a checked stack; only a green check on the current head and an exact prefix merges.
    /// Outside the crate the way in is [`crate::mapqueue::admit_fresh_map`].
    pub(crate) fn admit(&mut self, check: &Check, green: bool) -> Result<Admitted, AdmitError> {
        self.validate(check)?;
        if !green {
            return Ok(Admitted { merged: Vec::new() });
        }
        let merged: Vec<Entry> = self.entries.drain(..check.stack.len()).collect();
        if let Some(last) = merged.last() {
            self.head = last.change.clone();
        }
        Ok(Admitted { merged })
    }

    /// Red check: remove the culprit, the rest keep their order and must be re-checked.
    pub fn fail(&mut self, check: &Check, culprit: &str) -> Result<Failed, AdmitError> {
        self.validate(check)?;
        if !check.stack.iter().any(|c| c == culprit) {
            return Err(AdmitError::NotInStack);
        }
        let pos = self
            .entries
            .iter()
            .position(|e| e.change == culprit)
            .ok_or(AdmitError::NotInStack)?;
        let removed = self.entries.remove(pos);
        Ok(Failed {
            removed,
            recheck: self.entries.clone(),
            counter_delta: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(unit: &str, change: &str) -> Entry {
        Entry {
            unit: unit.into(),
            change: change.into(),
        }
    }

    fn queue(n: usize) -> Queue {
        let mut q = Queue::new("m0");
        for i in 1..=n {
            assert!(q.push(entry(&format!("U-{i}"), &format!("c{i}"))).is_ok());
        }
        q
    }

    fn check(base: &str, ids: &[&str]) -> Check {
        Check {
            base: base.into(),
            stack: ids.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn stale_base_changes_nothing() {
        let mut q = queue(2);
        let before = q.clone();
        assert_eq!(q.admit(&check("other", &["c1"]), true), Err(AdmitError::StaleBase));
        assert_eq!(q, before);
    }

    #[test]
    fn skipping_an_entry_is_not_prefix() {
        let mut q = queue(3);
        let before = q.clone();
        assert_eq!(q.admit(&check("m0", &["c2"]), true), Err(AdmitError::NotPrefix));
        assert_eq!(q.admit(&check("m0", &["c1", "c3"]), true), Err(AdmitError::NotPrefix));
        assert_eq!(q, before);
    }

    #[test]
    fn green_advances_head_and_removes_checked() {
        let mut q = queue(3);
        let done = q.admit(&check("m0", &["c1", "c2"]), true);
        assert_eq!(
            done,
            Ok(Admitted {
                merged: vec![entry("U-1", "c1"), entry("U-2", "c2")]
            })
        );
        assert_eq!(q.head, "c2");
        assert_eq!(q.window(5), vec![entry("U-3", "c3")]);
    }

    #[test]
    fn red_changes_nothing() {
        let mut q = queue(2);
        let before = q.clone();
        assert_eq!(
            q.admit(&check("m0", &["c1"]), false),
            Ok(Admitted { merged: Vec::new() })
        );
        assert_eq!(q, before);
    }

    #[test]
    fn stopped_queue_refuses() {
        let mut q = queue(2);
        q.stopped = true;
        assert_eq!(q.admit(&check("m0", &["c1"]), true), Err(AdmitError::Stopped));
    }

    #[test]
    fn duplicate_push_is_error() {
        let mut q = queue(2);
        assert_eq!(q.push(entry("U-9", "c1")), Err(AdmitError::Duplicate));
        assert_eq!(q.push(entry("U-1", "c9")), Err(AdmitError::Duplicate));
    }

    #[test]
    fn red_second_is_removed_and_rest_rechecked() {
        let mut q = queue(4);
        let f = q.fail(&check("m0", &["c1", "c2"]), "c2");
        let units: Vec<String> = f
            .iter()
            .flat_map(|f| f.recheck.iter().map(|e| e.unit.clone()))
            .collect();
        assert_eq!(units, ["U-1", "U-3", "U-4"]);
        assert_eq!(f.as_ref().map(|f| f.removed.clone()), Ok(entry("U-2", "c2")));
        assert_eq!(f.map(|f| f.counter_delta), Ok(1));
        assert_eq!(q.entries.len(), 3);
    }

    #[test]
    fn culprit_outside_stack_changes_nothing() {
        let mut q = queue(3);
        let before = q.clone();
        assert_eq!(q.fail(&check("m0", &["c1"]), "c3"), Err(AdmitError::NotInStack));
        assert_eq!(q.fail(&check("m0", &["c1"]), "zz"), Err(AdmitError::NotInStack));
        assert_eq!(q, before);
    }

    #[test]
    fn fail_applies_base_prefix_and_stop_rules() {
        let mut q = queue(3);
        let before = q.clone();
        assert_eq!(q.fail(&check("other", &["c1"]), "c1"), Err(AdmitError::StaleBase));
        assert_eq!(q.fail(&check("m0", &["c2"]), "c2"), Err(AdmitError::NotPrefix));
        assert_eq!(q, before);
        q.stopped = true;
        assert_eq!(q.fail(&check("m0", &["c1"]), "c1"), Err(AdmitError::Stopped));
    }

    #[test]
    fn stack_longer_than_queue_is_not_prefix() {
        let mut q = queue(2);
        let long = check("m0", &["c1", "c2", "c3"]);
        assert_eq!(q.admit(&long, true), Err(AdmitError::NotPrefix));
        assert_eq!(q.fail(&long, "c1"), Err(AdmitError::NotPrefix));
        assert_eq!(q.entries.len(), 2);
    }
}
