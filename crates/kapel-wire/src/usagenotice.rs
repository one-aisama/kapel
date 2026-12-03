//! The usage threshold as one waiting item of the owner's notifications for each episode (R-039).

use crate::base::draft_in;
use crate::inbox::{record_item, record_withdrawal, waiting_from_events};
use crate::settingslog::settings_from_events;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;

const EPISODE_OVER: &str = "usage_episode_over";

/// The id of the item that raised the project's episode, while that episode is not over.
fn open_episode(events: &[Recorded], project: &str) -> Option<String> {
    let mut open = None;
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let Some(data) = &event.data else { continue };
        if event.kind == "inbox_item_added" && data["kind"] == InboxKind::UsageThreshold.machine_name() {
            open = data["id"].as_str().map(str::to_string);
        } else if event.kind == EPISODE_OVER {
            open = None;
        }
    }
    open
}

/// Raises one item when the reading reaches the stop threshold and withdraws it when the reading falls
/// below; an answered item is not raised again until the episode is over.
pub fn sync(core: &mut Core, project: &str, now_secs: u64, reading_percent: u32) -> Result<(), CoreError> {
    // The time matters only for the readings of connections, which are not looked at here.
    let _ = now_secs;
    let events = core.events_after(0);
    let settings = settings_from_events(events, project).map_err(|e| CoreError::JournalFault(e.to_string()))?;
    let stop = settings.get("usage_stop_percent").unwrap_or(99);
    let reached = u64::from(reading_percent) >= stop;
    match open_episode(events, project) {
        None if reached => {
            // The item's own record is the next one of the journal.
            let seq = events.last().map_or(0, |r| r.event().seq) + 1;
            let id = format!("usage-{project}-{seq}");
            let title = "Usage reached the threshold: no new work is given out";
            let item = InboxItem::new(&id, project, InboxKind::UsageThreshold, title, "usage")
                .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
            record_item(core, &item)
        }
        Some(id) if !reached => {
            let waiting = waiting_from_events(events).iter().any(|item| item.id == id);
            core.batch(|core| {
                if waiting {
                    record_withdrawal(core, project, &id, "the usage fell below the threshold")?;
                }
                let over = draft_in(project, EPISODE_OVER, Role::Program, None, json!({}));
                core.record(over).map(drop)
            })
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::{WaitingItem, answered_event};
    use crate::testdir::TestDir;
    use kapel_word::{Inbox, Origin, WordRecorder};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn open(name: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("usagenotice", name)?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn waiting(core: &Core) -> Vec<WaitingItem> {
        waiting_from_events(core.events_after(0))
    }

    /// The id that the last raising record of the journal has to carry.
    fn raised_id(core: &Core) -> String {
        let events = core.events_after(0).iter().map(Recorded::event);
        let added = events.filter(|e| e.kind == "inbox_item_added").last();
        format!("usage-p-{}", added.map_or(0, |e| e.seq))
    }

    #[test]
    fn raised_once_withdrawn_on_recovery_and_raised_again() -> R {
        let (_dir, mut core) = open("episodes")?;
        sync(&mut core, "p", 10, 98)?;
        assert!(waiting(&core).is_empty());
        for percent in [99, 100, 99] {
            sync(&mut core, "p", 10, percent)?;
        }
        let first = waiting(&core);
        assert_eq!((first.len(), first[0].kind.as_str()), (1, "usage_threshold"));
        assert_eq!(first[0].title, "Usage reached the threshold: no new work is given out");
        assert_eq!(first[0].id, raised_id(&core));
        sync(&mut core, "p", 10, 5)?;
        assert!(waiting(&core).is_empty());
        sync(&mut core, "p", 10, 99)?;
        let again = waiting(&core);
        assert_eq!(again.len(), 1);
        assert_ne!(again[0].id, first[0].id);
        assert_eq!(again[0].id, raised_id(&core));
        Ok(())
    }

    #[test]
    fn answered_item_is_not_raised_again_in_its_episode() -> R {
        let (_dir, mut core) = open("answered")?;
        sync(&mut core, "p", 10, 99)?;
        let id = waiting(&core)[0].id.clone();
        let mut inbox = Inbox::default();
        let item = InboxItem::new(&id, "p", InboxKind::UsageThreshold, "t", "usage");
        inbox
            .add(item.map_err(|e| format!("{e:?}"))?)
            .map_err(|e| format!("{e:?}"))?;
        let origin = Origin::OwnerPanel { panel: "main".into() };
        let mut recorder = WordRecorder::new();
        let answer = inbox.answer(&id, origin, None, "Seen".into(), 5, None, None, &mut recorder);
        core.record(answered_event(&answer.map_err(|e| format!("{e:?}"))?))?;
        sync(&mut core, "p", 10, 99)?;
        assert!(waiting(&core).is_empty());
        sync(&mut core, "p", 10, 5)?;
        sync(&mut core, "p", 10, 99)?;
        assert_eq!(waiting(&core).len(), 1);
        Ok(())
    }
}
