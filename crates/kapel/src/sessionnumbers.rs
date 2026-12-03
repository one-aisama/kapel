//! One allocator of session numbers for the whole process: no number is given twice (R-060).

use kapel_journal::Recorded;
use kapel_sessions::Registry;
use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// What this process has given: the lowest count still free, and the names built on a journal event.
struct Given {
    next: u64,
    names: BTreeSet<String>,
}

static GIVEN: Mutex<Given> = Mutex::new(Given {
    next: 0,
    names: BTreeSet::new(),
});

fn given() -> MutexGuard<'static, Given> {
    GIVEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The next session number: never below `floor`, the first one the journal had free, and never one given before.
pub fn next_number(floor: u64) -> u64 {
    let mut given = given();
    let number = given.next.max(floor);
    given.next = number.saturating_add(1);
    number
}

/// A session number built on `base`: `base` itself while neither the journal nor this process has used it,
/// else the first free one of `base-2`, `base-3` and so on.
pub fn next_name(base: &str, events: &[Recorded]) -> String {
    let used = Registry::from_events(events);
    let mut given = given();
    let mut name = base.to_string();
    let mut copy = 1u64;
    while used.get(&name).is_some() || !given.names.insert(name.clone()) {
        copy += 1;
        name = format!("{base}-{copy}");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef, created_event};

    #[test]
    fn a_number_is_not_below_the_floor_and_not_given_twice() {
        let first = next_number(50);
        assert!(first >= 50);
        assert!(next_number(1) > first);
    }

    #[test]
    fn a_name_the_journal_or_the_process_has_used_is_not_given() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-sessionnumbers", "name")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let new = NewSession {
            device: "local".into(),
            folder: "f".into(),
            role: Role::Center,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "s".into(),
            package_version: "1".into(),
        };
        let record = SessionRecord::new(new, system, "used-4".into())?;
        let created = created_event(&record, "p").into_event(core.next_seq()?);
        core.append(created)?;
        assert_eq!(next_name("used-4", core.events_after(0)), "used-4-2");
        assert_eq!(next_name("used-4", &[]), "used-4");
        assert_eq!(next_name("used-4", core.events_after(0)), "used-4-3");
        Ok(())
    }
}
