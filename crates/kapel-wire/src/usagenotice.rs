//! The usage threshold as one waiting item of the owner's notifications for each episode (R-039).

use crate::base::draft_in;
use crate::inbox::{record_item, record_withdrawal, waiting_from_events};
use crate::settingslog::settings_from_events;
use crate::usageaction::{AtThreshold, usage_action};
use crate::usagemeter::connection_percent;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_project::connections::project_connections;
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;
use std::collections::BTreeMap;

const EPISODE_OVER: &str = "usage_episode_over";
/// The subject of the item of a project that lists no connections; a listed one's is its connection.
const UNLISTED: &str = "usage";

/// The project's episodes that are not over: the subject and the id of the item that raised each.
fn open_episodes(events: &[Recorded], project: &str) -> BTreeMap<String, String> {
    let mut open = BTreeMap::new();
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let Some(data) = &event.data else { continue };
        if event.kind == "inbox_item_added" && data["kind"] == InboxKind::UsageThreshold.machine_name() {
            if let (Some(subject), Some(id)) = (data["subject"].as_str(), data["id"].as_str()) {
                open.insert(subject.to_string(), id.to_string());
            }
        } else if event.kind == EPISODE_OVER {
            open.remove(data["connection"].as_str().unwrap_or(UNLISTED));
        }
    }
    open
}

/// Raises one item for each connection of the project that reached the stop threshold (only for the primary
/// one when the project's system stops there), or for `reading_percent` when the project lists none, and
/// withdraws it when that no longer holds; an answered item is not raised again until its episode is over.
pub fn sync(core: &mut Core, project: &str, now_secs: u64, reading_percent: u32) -> Result<(), CoreError> {
    let events = core.events_after(0);
    let settings = settings_from_events(events, project).map_err(|e| CoreError::JournalFault(e.to_string()))?;
    let stop = settings.get("usage_stop_percent").unwrap_or(99);
    let reached = |percent: u32| u64::from(percent) >= stop;
    let mut happens = "no new work is given out";
    let high: Vec<String> = match project_connections(project, events) {
        Some(mut listing) => {
            match usage_action(events, project) {
                AtThreshold::Stop => listing.connections.retain(|name| *name == listing.primary),
                AtThreshold::HandOver => happens = "work goes to another connection, or waits when none is free",
            }
            (listing.connections.into_iter())
                .filter(|name| connection_percent(events, name, now_secs).is_some_and(reached))
                .collect()
        }
        None if reached(reading_percent) => vec![UNLISTED.to_string()],
        None => Vec::new(),
    };
    let open = open_episodes(events, project);
    let waiting = waiting_from_events(events);
    for (subject, id) in open.iter().filter(|(subject, _)| !high.contains(subject)) {
        core.batch(|core| {
            if waiting.iter().any(|item| item.id == *id) {
                record_withdrawal(core, project, id, "the usage no longer holds at the threshold")?;
            }
            let data = json!({"connection": subject});
            let over = draft_in(project, EPISODE_OVER, Role::Program, None, data);
            core.record(over).map(drop)
        })?;
    }
    for subject in high.iter().filter(|subject| !open.contains_key(*subject)) {
        // The item's own record is the next one of the journal.
        let seq = core.events_after(0).last().map_or(0, |r| r.event().seq) + 1;
        let (named, of) = if subject == UNLISTED {
            (String::new(), String::new())
        } else {
            (format!("-{subject}"), format!(" of connection {subject}"))
        };
        let id = format!("usage-{project}{named}-{seq}");
        let title = format!("Usage{of} reached the threshold: {happens}");
        let item = InboxItem::new(&id, project, InboxKind::UsageThreshold, &title, subject)
            .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
        record_item(core, &item)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::{WaitingItem, answered_event};
    use crate::testdir::TestDir;
    use kapel_env::package::{Package, Version};
    use kapel_journal::KAPEL_WIDE;
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::connections::CONNECTIONS_SET;
    use kapel_project::projectsystem::SWITCHED;
    use kapel_project::registry::registration_event;
    use kapel_system::connection::{Connection, added_event};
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
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let added = events.rfind(|e| e.kind == "inbox_item_added");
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

    /// The project "p", built by "web" with `action`, that lists the connections "a" and "b", "b" primary.
    fn listed(core: &mut Core, action: &str) -> R {
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let package = Package {
            version: Version(1),
            elements: Vec::new(),
            docs: Vec::new(),
        };
        let owner = |project, kind, data| draft_in(project, kind, Role::Owner, None, data);
        let switched = owner("p", SWITCHED, json!({"system": "web"}));
        core.record(registration_event(
            &Registration { card, package },
            switched.who.clone(),
        )?)?;
        core.record(switched)?;
        for name in ["a", "b"] {
            core.record(added_event(&Connection {
                name: name.into(),
                harness: "h".into(),
                login: name.into(),
                device: "d1".into(),
            }))?;
        }
        let listing = json!({"connections": ["a", "b"], "primary": "b"});
        core.record(owner("p", CONNECTIONS_SET, listing))?;
        let set = json!({"system": "web", "action": action});
        core.record(owner(KAPEL_WIDE, "system_usage_action_set", set))?;
        Ok(())
    }

    fn read(core: &mut Core, connection: &str, percent: u32) -> R {
        let data = json!({"connection": connection, "kind": "five_hour", "resets_at": 100, "percent": percent});
        core.record(draft_in("p", "rate_limit", Role::Program, None, data))?;
        Ok(())
    }

    /// The connection of each waiting item, after checking its title and id.
    fn named(core: &Core, happens: &str) -> Vec<String> {
        let mut names = Vec::new();
        for item in waiting(core) {
            let rest = item.id.strip_prefix("usage-p-").unwrap_or_default();
            let name = rest.split_once('-').map_or("", |(name, _)| name);
            let title = format!("Usage of connection {name} reached the threshold: {happens}");
            assert_eq!(item.title, title, "{}", item.id);
            names.push(name.to_string());
        }
        names.sort();
        names
    }

    #[test]
    fn listed_connections_are_named_and_followed_by_their_own_readings() -> R {
        let hand_over = "work goes to another connection, or waits when none is free";
        let table: [(&str, &str, &[&str], &[&str]); 2] = [
            ("hand_over", hand_over, &["a", "b"], &["a"]),
            ("stop", "no new work is given out", &["b"], &[]),
        ];
        for (action, happens, raised, left) in table {
            let (_dir, mut core) = open(action)?;
            listed(&mut core, action)?;
            sync(&mut core, "p", 10, 100)?;
            assert!(waiting(&core).is_empty());
            read(&mut core, "a", 99)?;
            read(&mut core, "b", 100)?;
            sync(&mut core, "p", 10, 0)?;
            sync(&mut core, "p", 10, 0)?;
            assert_eq!(named(&core, happens), raised);
            read(&mut core, "b", 3)?;
            sync(&mut core, "p", 10, 100)?;
            assert_eq!(named(&core, happens), left);
            read(&mut core, "b", 99)?;
            sync(&mut core, "p", 10, 0)?;
            assert_eq!(named(&core, happens), raised);
        }
        Ok(())
    }
}
