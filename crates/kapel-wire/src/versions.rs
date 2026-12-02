//! A green snapshot gets a version number, recorded in the journal (R-080).

use crate::base::draft_in;
use crate::inbox::record_item;
use crate::release::{ReplayError, replay_releases};
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_merge::version::{Channels, Version, VersionError, VersionRecord};
use kapel_model::Role;
use kapel_word::{InboxError, InboxItem, InboxKind};
use serde_json::{Value, json};

const PUBLISHED: &str = "version_published";

/// Why the versions were not read, or a version was not published.
#[derive(Debug, thiserror::Error)]
pub enum VersionsError {
    /// A field of the publish event is missing or bad.
    #[error("version event {seq} has a missing or bad field")]
    Unreadable { seq: u64 },
    #[error(transparent)]
    Replay(#[from] ReplayError),
    #[error("commit {commit} already has a version")]
    CommitPublished { commit: String },
    #[error("no snapshot number is left")]
    SnapshotsExhausted,
    #[error(transparent)]
    Refused(#[from] VersionError),
    #[error("the inbox item was refused: {0:?}")]
    Inbox(InboxError),
    #[error("journal write failed: {0:?}")]
    Core(CoreError),
}

impl From<CoreError> for VersionsError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

fn published<'a>(events: &'a [Recorded], project: &'a str) -> impl Iterator<Item = &'a Event> {
    let all = events.iter().map(Recorded::event);
    all.filter(move |e| e.kind == PUBLISHED && e.project == project)
}

/// The version and commit a publish event holds; `None` if a field is missing or bad.
fn read_record(data: Option<&Value>) -> Option<(VersionRecord, &str)> {
    let data = data?;
    let record = VersionRecord {
        version: data.get("version")?.as_str()?.parse().ok()?,
        snapshot: u32::try_from(data.get("snapshot")?.as_u64()?).ok()?,
    };
    Some((record, data.get("commit")?.as_str()?))
}

/// The channels of a project rebuilt from the journal: published versions, then the recorded answers.
pub fn channels_from_journal(events: &[Recorded], project: &str) -> Result<Channels, VersionsError> {
    let mut channels = Channels::default();
    for e in published(events, project) {
        let unreadable = VersionsError::Unreadable { seq: e.seq };
        let (record, _) = read_record(e.data.as_ref()).ok_or(unreadable)?;
        channels.fast.push(record.version);
        channels.versions.push(record);
    }
    replay_releases(&mut channels, project, events)?;
    Ok(channels)
}

/// Gives the green snapshot of `commit` the next version, and asks the owner about its release.
/// The publish event and the waiting item are written together; a refusal records nothing.
pub fn publish_version(core: &mut Core, project: &str, commit: &str) -> Result<Version, VersionsError> {
    let events = core.events_after(0);
    let mut channels = channels_from_journal(events, project)?;
    let holds = |e: &Event| read_record(e.data.as_ref()).is_some_and(|(_, held)| held == commit);
    if published(events, project).any(holds) {
        let commit = commit.to_string();
        return Err(VersionsError::CommitPublished { commit });
    }
    let highest = channels.versions.iter().map(|r| r.snapshot).max();
    let snapshot = highest.unwrap_or(0).checked_add(1);
    let snapshot = snapshot.ok_or(VersionsError::SnapshotsExhausted)?;
    let version = channels.publish_green(snapshot)?;
    let data = json!({"version": version.to_string(), "snapshot": snapshot, "commit": commit});
    let mut event = draft_in(project, PUBLISHED, Role::Program, None, data);
    event.commit = Some(commit.to_string());
    let id = format!("version-{project}-{version}");
    let title = format!("Release version {version}?");
    let subject = version.to_string();
    let item = InboxItem::new(&id, project, InboxKind::VersionRelease, &title, &subject);
    let item = item.map_err(VersionsError::Inbox)?;
    core.batch(|core| {
        core.record(event)?;
        record_item(core, &item)
    })?;
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::waiting_from_events;
    use crate::testdir::TestDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn two_publishes_are_in_the_fast_channel_after_reopen_with_two_waiting_items() -> R {
        let dir = TestDir::new("versions", "two")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let first = publish_version(&mut core, "p", "aaa")?;
        let second = publish_version(&mut core, "p", "bbb")?;
        assert_eq!(
            (first.to_string(), second.to_string()),
            ("0.1.0".into(), "0.1.1".into())
        );
        drop(core);
        let core = Core::open(&dir.join("j.jsonl"))?;
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.fast, [first, second]);
        let snapshots: Vec<u32> = channels.versions.iter().map(|r| r.snapshot).collect();
        assert_eq!(snapshots, [1, 2]);
        let waiting = waiting_from_events(core.events_after(0));
        let ids: Vec<&str> = waiting.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["version-p-0.1.0", "version-p-0.1.1"]);
        assert!(waiting.iter().all(|w| w.kind == "version_release"));
        assert!(waiting[1].title.contains("0.1.1"));
        let events = core.events_after(0).iter().map(Recorded::event);
        let items = events.filter(|e| e.kind == "inbox_item_added");
        let subjects: Vec<&Value> = items.filter_map(|e| e.data.as_ref()?.get("subject")).collect();
        assert_eq!(subjects, ["0.1.0", "0.1.1"]);
        let record = published(core.events_after(0), "p").next().ok_or("no event")?;
        assert_eq!(
            (record.who.role, record.commit.as_deref()),
            (Role::Program, Some("aaa"))
        );
        Ok(())
    }

    #[test]
    fn the_same_commit_twice_records_nothing() -> R {
        let dir = TestDir::new("versions", "same")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        publish_version(&mut core, "p", "aaa")?;
        let events = core.events_after(0).len();
        let again = publish_version(&mut core, "p", "aaa");
        assert!(matches!(again, Err(VersionsError::CommitPublished { commit }) if commit == "aaa"));
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }
}
