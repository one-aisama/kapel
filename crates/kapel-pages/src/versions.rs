//! The versions page of a project: its fast and stable channels, folded from the journal (R-080, R-081, R-082).

use kapel_journal::Recorded;
use kapel_link::{VersionRow, VersionsPage};
use kapel_wire::versions::{VersionsError, channels_from_journal};

/// The text field `key` of the event that published or restored the version `number`.
fn held(events: &[Recorded], project: &str, number: &str, key: &str) -> Option<String> {
    let all = events.iter().map(Recorded::event).filter(|e| e.project == project);
    let mut data = all
        .filter(|e| e.kind == "version_published" || e.kind == "version_restored")
        .filter_map(|e| e.data.as_ref());
    let found = data.find(|d| d.get("version").and_then(|v| v.as_str()) == Some(number))?;
    Some(found.get(key)?.as_str()?.to_string())
}

/// One row per version of the fast channel, newest first.
pub fn page(events: &[Recorded], project: &str) -> Result<VersionsPage, VersionsError> {
    let channels = channels_from_journal(events, project)?;
    let rows = channels.versions.iter().rev().map(|record| {
        let version = record.version.to_string();
        VersionRow {
            snapshot: record.snapshot,
            commit: held(events, project, &version, "commit").unwrap_or_default(),
            stable: channels.stable.contains(&record.version),
            restored_of: held(events, project, &version, "of"),
            version,
        }
    });
    Ok(VersionsPage {
        versions: rows.collect(),
        current_stable: channels.stable.last().map(ToString::to_string),
    })
}

#[cfg(test)]
mod tests {
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_link::{Page, Query, VersionRow};
    use kapel_wire::release::release_version;
    use kapel_wire::versions::{channels_from_journal, publish_version};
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
        let first = publish_version(&mut core, "p", "aaa")?;
        publish_version(&mut core, "p", "bbb")?;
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
        };
        assert_eq!(
            page.versions,
            [row("0.1.1", 2, "bbb", false), row("0.1.0", 1, "aaa", true)]
        );
        assert_eq!(page.current_stable.as_deref(), Some("0.1.0"));
        Ok(())
    }
}
