//! A green snapshot gets a version number, and a restored one returns to stable (R-080, R-082).

use crate::base::draft_in;
use crate::declaredvalue::effective_settings;
use crate::inbox::{record_item, record_withdrawal, waiting_from_events};
use crate::release::{ReplayError, replay_releases};
use kapel_core::core::{Core, CoreError};
use kapel_env::declared::Value as Setting;
use kapel_journal::{Event, Recorded};
use kapel_merge::changelog::{Entry, render};
use kapel_merge::growth::{Kind, Rule};
use kapel_merge::version::{Channels, Version, VersionError, VersionRecord};
use kapel_model::Role;
use kapel_word::{InboxError, InboxItem, InboxKind};
use serde_json::{Value, json};

const PUBLISHED: &str = "version_published";
pub(crate) const RESTORED: &str = "version_restored";
pub(crate) const ROLLBACK_ASKED: &str = "version_rollback_asked";
const ROLLBACK_FAILED: &str = "rollback_failed";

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
    #[error("version {of} is not in the stable channel")]
    NotStable { of: Version },
    #[error("no version number is left")]
    VersionsExhausted,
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

/// The events of a project that give a version a record: published and restored ones.
fn recorded<'a>(events: &'a [Recorded], project: &'a str) -> impl Iterator<Item = &'a Event> {
    let all = events.iter().map(Recorded::event);
    all.filter(move |e| (e.kind == PUBLISHED || e.kind == RESTORED) && e.project == project)
}

/// The commit whose code `version` holds, from its published or restored record.
pub(crate) fn commit_of<'a>(events: &'a [Recorded], project: &'a str, version: Version) -> Option<&'a str> {
    let records = recorded(events, project).filter_map(|e| read_record(e.data.as_ref()));
    let mut of_version = records.filter(|(r, _)| r.version == version);
    of_version.next().map(|(_, commit)| commit)
}

/// A restore takes its bad version out of stable; `None`, with `stable` unchanged, if the restore event
/// does not name it readably.
pub(crate) fn take_out_bad(stable: &mut Vec<Version>, restore: &Event) -> Option<()> {
    let bad: Version = restore.data.as_ref()?.get("bad")?.as_str()?.parse().ok()?;
    stable.retain(|v| *v != bad);
    Some(())
}

/// The channels of a project rebuilt from the journal: published and restored versions, then the
/// recorded answers; stable holds released and restored versions in journal order, without the bad ones a
/// restore took out and no later release put back.
pub fn channels_from_journal(events: &[Recorded], project: &str) -> Result<Channels, VersionsError> {
    let mut channels = Channels::default();
    for e in recorded(events, project) {
        let unreadable = VersionsError::Unreadable { seq: e.seq };
        let (record, _) = read_record(e.data.as_ref()).ok_or(unreadable)?;
        channels.fast.push(record.version);
        channels.versions.push(record);
    }
    replay_releases(&mut channels, project, events)?;
    let all = events.iter().map(Recorded::event);
    let moves = all.filter(|e| (e.kind == RESTORED || e.kind == "version_released") && e.project == project);
    channels.stable.clear();
    for e in moves {
        let unreadable = || VersionsError::Unreadable { seq: e.seq };
        if e.kind == RESTORED {
            take_out_bad(&mut channels.stable, e).ok_or_else(unreadable)?;
        }
        let version = e.data.as_ref().and_then(|d| d.get("version")?.as_str()?.parse().ok());
        channels.stable.push(version.ok_or_else(unreadable)?);
    }
    Ok(channels)
}

/// The growth rule of the effective setting `version_rule`; a project without one keeps the patch part only.
fn rule_of(events: &[Recorded], project: &str) -> Rule {
    let found = effective_settings(events, project).unwrap_or_default().into_iter();
    let rule = found.map(|e| e.setting).find(|s| s.declaration.name == "version_rule");
    match rule.map(|s| s.current) {
        Some(Setting::Text(text)) if text == "semver" => Rule::ByKind,
        _ => Rule::PatchOnly,
    }
}

/// True when the effective setting `changelog` of the project is `on`; a project without one keeps no list.
fn changelog_on(events: &[Recorded], project: &str) -> bool {
    let found = effective_settings(events, project).unwrap_or_default().into_iter();
    let mut found = found.map(|e| e.setting).filter(|s| s.declaration.name == "changelog");
    found.any(|s| matches!(s.current, Setting::Text(text) if text == "on"))
}

/// Publishes the version of `commit` without a list of changes.
pub fn publish_version(core: &mut Core, project: &str, commit: &str, kinds: &[Kind]) -> Result<Version, VersionsError> {
    publish_version_noted(core, project, commit, kinds, &[])
}

/// Gives the green snapshot of `commit` the next version, grown by the setting `version_rule` and the `kinds`
/// of the units in the snapshot, and asks the owner about its release. With the setting `changelog` on, the
/// event data keeps the text of `entries` under `changelog`; off keeps no key.
/// Older waiting release items of the project are withdrawn as superseded.
/// The publish event and the waiting item are written together; a refusal records nothing.
pub fn publish_version_noted(
    core: &mut Core,
    project: &str,
    commit: &str,
    kinds: &[Kind],
    entries: &[Entry],
) -> Result<Version, VersionsError> {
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
    let version = channels.publish_green_by(snapshot, rule_of(events, project), kinds)?;
    let mut data = json!({"version": version.to_string(), "snapshot": snapshot, "commit": commit});
    if changelog_on(events, project) {
        data["changelog"] = render(&version.to_string(), entries).into();
    }
    let mut event = draft_in(project, PUBLISHED, Role::Program, None, data);
    event.commit = Some(commit.to_string());
    let id = format!("version-{project}-{version}");
    let title = format!("Release version {version}?");
    let subject = version.to_string();
    let item = InboxItem::new(&id, project, InboxKind::VersionRelease, &title, &subject);
    let item = item.map_err(VersionsError::Inbox)?;
    let older: Vec<String> = waiting_from_events(events)
        .into_iter()
        .filter(|w| w.project == project && w.kind == "version_release")
        .map(|w| w.id)
        .collect();
    let reason = format!("superseded by {version}");
    core.batch(|core| {
        for id in &older {
            record_withdrawal(core, project, id, &reason)?;
        }
        core.record(event)?;
        record_item(core, &item)
    })?;
    Ok(version)
}

/// The asked rollbacks of a project that neither restored stable nor failed yet, as `(of, bad)`.
pub fn pending_rollbacks<'a>(
    events: &'a [Recorded],
    project: &'a str,
) -> impl Iterator<Item = (Version, Version)> + 'a {
    let version = |e: &Event, key: &str| e.data.as_ref()?.get(key)?.as_str()?.parse::<Version>().ok();
    events.iter().enumerate().filter_map(move |(at, recorded)| {
        let e = recorded.event();
        if e.kind != ROLLBACK_ASKED || e.project != project {
            return None;
        }
        let (of, bad) = (version(e, "of")?, version(e, "bad")?);
        let ended = |later: &Recorded| {
            let later = later.event();
            let restored = later.kind == RESTORED && version(later, "bad") == Some(bad);
            let failed = later.kind == ROLLBACK_FAILED && version(later, "version") == Some(bad);
            later.project == project && (restored || failed)
        };
        (!events[at + 1..].iter().any(ended)).then_some((of, bad))
    })
}

/// Ends the rollback of `bad` as failed: stable is unchanged. The record and the owner's item are written together.
pub fn fail_rollback(core: &mut Core, project: &str, bad: Version, reason: &str) -> Result<(), VersionsError> {
    let data = json!({"version": bad.to_string(), "reason": reason});
    let event = draft_in(project, ROLLBACK_FAILED, Role::Program, None, data);
    // The event count keeps the id of a second failed try apart from the first.
    let id = format!("rollback-failed-{project}-{bad}-{}", core.events_after(0).len());
    let title = format!("Rollback of {bad} failed: stable still holds the bad version");
    let item = InboxItem::new(&id, project, InboxKind::RollbackMessage, &title, &bad.to_string());
    let item = item.map_err(VersionsError::Inbox)?;
    core.batch(|core| {
        core.record(event)?;
        record_item(core, &item)?;
        Ok(())
    })
}

/// Returns the code of the stable version `of` to stable under the next number above every recorded version,
/// because `bad` was judged bad; returns the commit of `of`. The record and then the rollback notice are written
/// together.
pub fn restore_version(core: &mut Core, project: &str, bad: Version, of: Version) -> Result<String, VersionsError> {
    let events = core.events_after(0);
    let channels = channels_from_journal(events, project)?;
    let newest = channels.versions.iter().map(|r| r.version).max();
    let Some(newest) = newest.filter(|_| channels.stable.contains(&of)) else {
        return Err(VersionsError::NotStable { of });
    };
    let patch = newest.patch.checked_add(1).ok_or(VersionsError::VersionsExhausted)?;
    let release_as = Version { patch, ..newest };
    let commit = commit_of(events, project, of).ok_or(VersionsError::NotStable { of })?;
    let commit = commit.to_string();
    let highest = channels.versions.iter().map(|r| r.snapshot).max();
    let snapshot = highest
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(VersionsError::SnapshotsExhausted)?;
    let data = json!({
        "version": release_as.to_string(), "of": of.to_string(), "bad": bad.to_string(),
        "snapshot": snapshot, "commit": commit,
    });
    let mut event = draft_in(project, RESTORED, Role::Program, None, data);
    event.commit = Some(commit.clone());
    let title = format!("Stable holds the code of {of} again under {release_as}");
    let subject = bad.to_string();
    let item = InboxItem::new(
        &format!("rollback-{project}-{bad}"),
        project,
        InboxKind::RollbackMessage,
        &title,
        &subject,
    );
    let item = item.map_err(VersionsError::Inbox)?;
    core.batch(|core| {
        core.record(event)?;
        record_item(core, &item)
    })?;
    Ok(commit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::waiting_from_events;
    use crate::newprojectrecord::fixtures::{package, system};
    use crate::projectlife::switch_project_system;
    use crate::release::release_version;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use crate::word::record_word;
    use kapel_env::change::Actor;
    use kapel_env::class::Element;
    use kapel_env::class::{Class, ElementKind};
    use kapel_journal::Who;
    use kapel_merge::changelog::Group;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_system::record::Author;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};

    type R = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn two_publishes_are_in_the_fast_channel_after_reopen_with_the_newer_item_waiting() -> R {
        let dir = TestDir::new("versions", "two")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let first = publish_version(&mut core, "p", "aaa", &[])?;
        let second = publish_version(&mut core, "p", "bbb", &[])?;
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
        assert_eq!(ids, ["version-p-0.1.1"]);
        assert!(waiting.iter().all(|w| w.kind == "version_release"));
        assert!(waiting[0].title.contains("0.1.1"));
        let events = core.events_after(0).iter().map(Recorded::event);
        let gone = events
            .filter(|e| e.kind == "inbox_item_withdrawn")
            .filter_map(|e| e.data.as_ref());
        let reasons: Vec<&Value> = gone.filter_map(|d| d.get("reason")).collect();
        assert_eq!(reasons, ["superseded by 0.1.1"]);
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

    fn project_with(core: &mut Core, name: &str, values: [&str; 2], default: &str) -> R {
        let who = Who {
            role: Role::Owner,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let center = Who {
            role: Role::Center,
            ..who.clone()
        };
        let author = Author::new(center).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let text = format!(
            "name = '{name}'\ngroup = 'release'\ndomain = {{ values = ['{}', '{}'] }}\n\
             default = '{default}'\nreason = 'test'",
            values[0], values[1]
        );
        let element = Element {
            id: name.into(),
            kind: ElementKind::Setting,
            class: Class::Quality,
            text,
            ..package().elements.remove(0)
        };
        let mut web = system();
        web.package.elements.push(element);
        create_system(core, asked, web).map_err(|e| format!("{e:?}"))?;
        let card = register(1, "p", ProjectKind::New, &package()).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&card, who.clone())?)?;
        switch_project_system(core, "p", who, "web")?;
        Ok(())
    }

    #[test]
    fn a_feature_unit_raises_the_minor_part_under_semver_and_the_patch_part_under_patch_only() -> R {
        for (rule, grown) in [("semver", "0.2.0"), ("patch_only", "0.1.1")] {
            let dir = TestDir::new("versions", rule)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            project_with(&mut core, "version_rule", ["patch_only", "semver"], rule)?;
            publish_version(&mut core, "p", "aaa", &[])?;
            let version = publish_version(&mut core, "p", "bbb", &[Kind::Fix, Kind::Feature])?;
            assert_eq!(version.to_string(), grown);
            let record = published(core.events_after(0), "p").last().ok_or("no event")?;
            assert_eq!(record.data.as_ref().and_then(|d| d["version"].as_str()), Some(grown));
        }
        Ok(())
    }

    #[test]
    fn the_list_of_changes_is_kept_under_changelog_when_the_setting_is_on_and_no_key_when_off() -> R {
        let line = |group, line: &str| Entry {
            group,
            line: line.into(),
        };
        let entries = [line(Group::Fixed, "Fix a crash"), line(Group::Added, "New export")];
        for setting in ["on", "off"] {
            let dir = TestDir::new("versions", setting)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            project_with(&mut core, "changelog", ["off", "on"], setting)?;
            publish_version_noted(&mut core, "p", "aaa", &[], &entries)?;
            let record = published(core.events_after(0), "p").last().ok_or("no event")?;
            let kept = record.data.as_ref().and_then(|d| d.get("changelog")?.as_str());
            let text = "## [0.1.0]\n\n### Added\n- New export\n\n### Fixed\n- Fix a crash\n";
            assert_eq!(kept, (setting == "on").then_some(text));
        }
        Ok(())
    }

    #[test]
    fn the_same_commit_twice_records_nothing() -> R {
        let dir = TestDir::new("versions", "same")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        publish_version(&mut core, "p", "aaa", &[])?;
        let events = core.events_after(0).len();
        let again = publish_version(&mut core, "p", "aaa", &[]);
        assert!(matches!(again, Err(VersionsError::CommitPublished { commit }) if commit == "aaa"));
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }

    /// The owner says yes on `v`, and it is released.
    fn say_yes_and_release(core: &mut Core, v: Version) -> R {
        let (text, target) = ("yes", v.to_string());
        let subject = Subject {
            project: "p".into(),
            target,
        };
        let word = OwnerWord {
            kind: WordKind::Version,
            text: text.into(),
            subject,
            at_ms: 7,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        };
        record_word(core, &word)?;
        let mut channels = channels_from_journal(core.events_after(0), "p")?;
        release_version(core, "p", &mut channels, &v).map_err(|e| format!("{e:?}"))?;
        Ok(())
    }

    #[test]
    fn a_restore_takes_the_bad_version_out_of_stable_until_a_new_yes_and_the_notice_waits() -> R {
        let dir = TestDir::new("versions", "restore")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let first = publish_version(&mut core, "p", "aaa", &[])?;
        let bad = publish_version(&mut core, "p", "bbb", &[])?;
        for v in [first, bad] {
            say_yes_and_release(&mut core, v)?;
        }
        let release_as = Version { patch: 2, ..bad };
        assert!(matches!(
            restore_version(&mut core, "p", bad, release_as),
            Err(VersionsError::NotStable { .. })
        ));
        assert_eq!(restore_version(&mut core, "p", bad, first)?, "aaa");
        drop(core);
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable, [first, release_as]);
        assert_eq!(channels.versions.iter().map(|r| r.snapshot).max(), Some(3));
        assert_eq!(channels.fast.last(), Some(&release_as));
        let waiting = waiting_from_events(core.events_after(0));
        let notice = waiting.iter().find(|w| w.id == "rollback-p-0.1.1").ok_or("no notice")?;
        assert!(notice.title.contains("0.1.0") && notice.title.contains("0.1.2"));
        say_yes_and_release(&mut core, bad)?;
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable, [first, release_as, bad]);
        Ok(())
    }
}
