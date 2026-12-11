//! The versions page of a project: its fast and stable channels, folded from the journal (R-080, R-081, R-082).

use crate::releasefiles::{card_line, kept_of};
use kapel_journal::Recorded;
use kapel_link::{KeptFile, KeptRow, VersionRow, VersionsPage};
use kapel_merge::releasekeep::Kept;
use kapel_reqs::releaselog::latest_version_word;
use kapel_wire::versions::{VersionsError, channels_from_journal};
use kapel_word::Verdict;

/// The text field `key` of the event that published or restored the version `number`.
fn held(events: &[Recorded], project: &str, number: &str, key: &str) -> Option<String> {
    let all = events.iter().map(Recorded::event).filter(|e| e.project == project);
    let mut data = all
        .filter(|e| e.kind == "version_published" || e.kind == "version_restored")
        .filter_map(|e| e.data.as_ref());
    let found = data.find(|d| d.get("version").and_then(|v| v.as_str()) == Some(number))?;
    Some(found.get(key)?.as_str()?.to_string())
}

/// The latest wait event of the release of `number` says the limiter was busy and the wait has not ended.
fn waits(events: &[Recorded], project: &str, number: &str) -> bool {
    let mut own = events.iter().map(Recorded::event).filter(|e| e.project == project);
    let last = own.rfind(|e| e.kind == "release_waits_slot" && e.data.as_ref().is_some_and(|d| d["version"] == number));
    last.and_then(|e| e.data.as_ref()).is_some_and(|d| d["over"] != true)
}

fn kept_row(kept: Kept) -> KeptRow {
    let files = kept.files.into_iter();
    KeptRow {
        files: files.map(|(path, sha256)| KeptFile { path, sha256 }).collect(),
        commit: kept.build.commit,
        package_version: kept.build.env_version,
        commands: kept.build.commands,
        folder: kept.folder,
    }
}

/// One row per version of the fast channel, newest first.
pub fn page(events: &[Recorded], project: &str) -> Result<VersionsPage, VersionsError> {
    let channels = channels_from_journal(events, project)?;
    let rows = channels.versions.iter().rev().map(|record| {
        let version = record.version.to_string();
        let stable = channels.stable.contains(&record.version);
        let declined =
            latest_version_word(events, project, record.version).is_some_and(|w| w.verdict == Some(Verdict::No));
        VersionRow {
            snapshot: record.snapshot,
            commit: held(events, project, &version, "commit").unwrap_or_default(),
            stable,
            restored_of: held(events, project, &version, "of"),
            declined,
            kept: kept_of(events, project, &version).map(kept_row),
            changelog: held(events, project, &version, "changelog"),
            waits_slot: !stable && !declined && waits(events, project, &version),
            version,
        }
    });
    Ok(VersionsPage {
        versions: rows.collect(),
        current_stable: channels.stable.last().map(ToString::to_string),
        release_files_off: card_line(events, project).is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::page;
    use crate::backend::Backend;
    use crate::live::NoLive;
    use crate::releasefiles::tests::project;
    use kapel_core::core::Core;
    use kapel_env::change::Actor;
    use kapel_env::declared::Value;
    use kapel_link::{KeptFile, KeptRow, Page, Query, VersionRow};
    use kapel_merge::releasekeep::{BuildRecord, keep};
    use kapel_merge::version::Version;
    use kapel_wire::declaredlog::override_setting;
    use kapel_wire::declaredvalue::effective_settings;
    use kapel_wire::release::release_version;
    use kapel_wire::releasekeepwire::record;
    use kapel_wire::versions::{channels_from_journal, publish_version, restore_version};
    use kapel_wire::word::record_word;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
    use serde_json::json;

    #[test]
    fn two_published_versions_one_released_are_answered_newest_first() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-versions-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": "project_registered", "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        let first = publish_version(&mut core, "p", "aaa", &[])?;
        publish_version(&mut core, "p", "bbb", &[])?;
        let subject = Subject {
            project: "p".into(),
            target: first.to_string(),
        };
        let word = OwnerWord {
            kind: WordKind::Version,
            text: "yes".into(),
            subject,
            at_ms: 7,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        };
        record_word(&mut core, &word)?;
        let mut channels = channels_from_journal(core.events_after(0), "p")?;
        release_version(&mut core, "p", &mut channels, &first).map_err(|e| format!("{e:?}"))?;
        let query = Query::ProjectVersions { project: "p".into() };
        let answer = Backend::new(NoLive).page_at(&core, &query, 0);
        drop(std::fs::remove_dir_all(&dir));
        let Ok(Page::ProjectVersions(page)) = answer else {
            return Err(format!("{answer:?}").into());
        };
        let row = |version: &str, snapshot, commit: &str, stable| VersionRow {
            version: version.into(),
            snapshot,
            commit: commit.into(),
            stable,
            restored_of: None,
            declined: false,
            kept: None,
            changelog: None,
            waits_slot: false,
        };
        assert_eq!(
            page.versions,
            [row("0.1.1", 2, "bbb", false), row("0.1.0", 1, "aaa", true)]
        );
        assert_eq!(page.current_stable.as_deref(), Some("0.1.0"));
        Ok(())
    }

    #[test]
    fn a_restored_version_is_a_stable_row_with_the_version_and_commit_it_holds()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-restored-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": "project_registered", "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        let first = publish_version(&mut core, "p", "aaa", &[])?;
        let bad = publish_version(&mut core, "p", "bbb", &[])?;
        for version in [first, bad] {
            let subject = Subject {
                project: "p".into(),
                target: version.to_string(),
            };
            let word = OwnerWord {
                kind: WordKind::Version,
                text: "yes".into(),
                subject,
                at_ms: 7,
                verdict: Some(Verdict::Yes),
                reason: None,
                plan_change: None,
            };
            record_word(&mut core, &word)?;
            let mut channels = channels_from_journal(core.events_after(0), "p")?;
            release_version(&mut core, "p", &mut channels, &version).map_err(|e| format!("{e:?}"))?;
        }
        restore_version(&mut core, "p", bad, first)?;
        let query = Query::ProjectVersions { project: "p".into() };
        let answer = Backend::new(NoLive).page_at(&core, &query, 0);
        drop(std::fs::remove_dir_all(&dir));
        let Ok(Page::ProjectVersions(page)) = answer else {
            return Err(format!("{answer:?}").into());
        };
        let restored = VersionRow {
            version: "0.1.2".into(),
            snapshot: 3,
            commit: "aaa".into(),
            stable: true,
            restored_of: Some("0.1.0".into()),
            declined: false,
            kept: None,
            changelog: None,
            waits_slot: false,
        };
        assert_eq!(page.versions.first(), Some(&restored));
        let stable: Vec<bool> = page.versions.iter().map(|row| row.stable).collect();
        assert_eq!(stable, [true, false, true]);
        assert_eq!(page.current_stable.as_deref(), Some("0.1.2"));
        Ok(())
    }

    #[test]
    fn a_version_answered_no_is_declined_until_a_later_yes() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-declined-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": "project_registered", "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        let versions = [
            publish_version(&mut core, "p", "aaa", &[])?,
            publish_version(&mut core, "p", "bbb", &[])?,
        ];
        publish_version(&mut core, "p", "ccc", &[])?;
        let mut answer = |version: &Version, verdict| {
            let subject = Subject {
                project: "p".into(),
                target: version.to_string(),
            };
            let word = OwnerWord {
                kind: WordKind::Version,
                text: "answer".into(),
                subject,
                at_ms: 7,
                verdict: Some(verdict),
                reason: None,
                plan_change: None,
            };
            record_word(&mut core, &word)
        };
        answer(&versions[0], Verdict::No)?;
        answer(&versions[0], Verdict::Yes)?;
        answer(&versions[1], Verdict::No)?;
        let found = page(core.events_after(0), "p")?;
        drop(std::fs::remove_dir_all(&dir));
        let declined: Vec<bool> = found.versions.iter().map(|row| row.declined).collect();
        assert_eq!(declined, [false, true, false]);
        Ok(())
    }

    #[test]
    fn a_row_waits_for_a_slot_until_the_wait_ends_or_the_version_is_declined() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut core = project("waits", "stable")?;
        let note = |core: &mut Core, kind: &str, data: serde_json::Value| -> Result<(), Box<dyn std::error::Error>> {
            let who = json!({"role": "program"});
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
            Ok(())
        };
        note(
            &mut core,
            "version_published",
            json!({"version": "1.0.0", "snapshot": 1, "commit": "aaa"}),
        )?;
        let waits = |core: &Core| page(core.events_after(0), "p").map(|p| p.versions[0].waits_slot);
        assert!(!waits(&core)?);
        note(
            &mut core,
            "release_waits_slot",
            json!({"version": "1.0.0", "over": false}),
        )?;
        assert!(waits(&core)?);
        note(
            &mut core,
            "release_waits_slot",
            json!({"version": "1.0.0", "over": true}),
        )?;
        assert!(!waits(&core)?);
        Ok(())
    }

    #[test]
    fn a_row_shows_what_its_release_kept_and_the_page_says_when_keeping_is_off()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut on = project("page", "stable")?;
        let mut off = project("page", "off")?;
        for core in [&mut on, &mut off] {
            for (version, snapshot) in [("1.0.0", 1), ("1.0.1", 2)] {
                let data = json!({"version": version, "snapshot": snapshot, "commit": "aaa"});
                let who = json!({"role": "program"});
                let event = json!({"seq": 0, "kind": "version_published", "project": "p", "who": who, "data": data});
                core.record(serde_json::from_value(event)?)?;
            }
        }
        let build = BuildRecord {
            commit: "abc".into(),
            env_version: 3,
            commands: vec!["make".into()],
        };
        let mut kept = keep(&[("a.txt".into(), b"abc".to_vec())], build);
        kept.folder = Some("out".into());
        record(&mut on, "p", "1.0.0", &kept)?;
        let found = page(on.events_after(0), "p")?;
        let expected = KeptRow {
            files: vec![KeptFile {
                path: "a.txt".into(),
                sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            }],
            commit: "abc".into(),
            package_version: 3,
            commands: vec!["make".into()],
            folder: Some("out".into()),
        };
        let kept: Vec<_> = found.versions.into_iter().map(|row| row.kept).collect();
        assert_eq!(kept, [None, Some(expected)]);
        assert!(!found.release_files_off);
        let found = page(off.events_after(0), "p")?;
        assert!(found.release_files_off);
        let kept: Vec<_> = found.versions.into_iter().map(|row| row.kept).collect();
        assert_eq!(kept, [None, None]);
        Ok(())
    }

    #[test]
    fn a_version_published_with_a_list_of_changes_answers_it_and_one_without_answers_none()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut core = project("changes", "off")?;
        let listed = json!({"version": "1.0.0", "snapshot": 1, "commit": "aaa", "changelog": "## 1.0.0"});
        let bare = json!({"version": "1.0.1", "snapshot": 2, "commit": "bbb"});
        for data in [listed, bare] {
            let who = json!({"role": "program"});
            let event = json!({"seq": 0, "kind": "version_published", "project": "p", "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
        }
        let found = page(core.events_after(0), "p")?;
        let lists: Vec<_> = found.versions.into_iter().map(|row| row.changelog).collect();
        assert_eq!(lists, [None, Some("## 1.0.0".to_string())]);
        Ok(())
    }

    #[test]
    fn files_kept_before_keeping_was_switched_off_stay_on_the_page() -> Result<(), Box<dyn std::error::Error>> {
        let mut core = project("switched", "stable")?;
        let data = json!({"version": "1.0.0", "snapshot": 1, "commit": "aaa"});
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": "version_published", "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        let build = BuildRecord {
            commit: "abc".into(),
            env_version: 3,
            commands: vec!["make".into()],
        };
        record(
            &mut core,
            "p",
            "1.0.0",
            &keep(&[("a.txt".into(), b"abc".to_vec())], build),
        )?;
        let before = page(core.events_after(0), "p")?;
        assert!(!before.release_files_off);
        assert!(before.versions.iter().all(|row| row.kept.is_some()));
        let settings: Vec<_> = effective_settings(core.events_after(0), "p")?
            .into_iter()
            .map(|found| found.setting)
            .collect();
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "release_files", off, &Actor::Center, "space")?;
        let after = page(core.events_after(0), "p")?;
        assert!(after.release_files_off);
        assert_eq!(after.versions, before.versions);
        Ok(())
    }
}
