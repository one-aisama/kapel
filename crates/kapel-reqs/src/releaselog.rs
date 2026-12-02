//! A version's release record and the owner's words on it, read from the journal (R-042).
//!
//! Events are in journal order: the position in the slice decides, never a time.

use kapel_journal::Recorded;
use kapel_merge::version::Version;
use kapel_model::Role;
use kapel_word::{OwnerWord, WordKind};
use serde_json::Value;

/// The position of the first release of `version` of `project`; a declined release is not one.
pub fn release_position(events: &[Recorded], project: &str, version: Version) -> Option<usize> {
    let target = version.to_string();
    events.iter().map(Recorded::event).position(|e| {
        let released = e.data.as_ref().and_then(|data| data.get("version"));
        e.kind == "version_released" && e.project == project && released.and_then(Value::as_str) == Some(&target)
    })
}

/// The latest word of the owner on `version` of `project` among `events`.
/// The word's subject names the project; the project of the event is not set for words.
pub fn latest_version_word(events: &[Recorded], project: &str, version: Version) -> Option<OwnerWord> {
    let target = version.to_string();
    events
        .iter()
        .rev()
        .map(Recorded::event)
        .filter(|e| e.kind == "owner_word" && e.who.role == Role::Owner)
        .filter_map(|e| serde_json::from_value::<OwnerWord>(e.data.clone()?).ok())
        .find(|w| w.kind == WordKind::Version && w.subject.project == project && w.subject.target == target)
}

/// Writes the events to a real journal in a temp folder and reads them back.
#[cfg(test)]
pub(crate) fn journaled(name: &str, events: &[Value]) -> Vec<Recorded> {
    /// A temp folder removed on drop, also when the test fails.
    struct TmpDir(std::path::PathBuf);

    impl Drop for TmpDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    let dir = TmpDir(std::env::temp_dir().join(format!("kapel-releaselog-{}-{name}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let path = dir.0.join("j.jsonl");
    let mut journal = kapel_journal::Journal::open(&path).unwrap();
    for event in events {
        journal.append(serde_json::from_value(event.clone()).unwrap()).unwrap();
    }
    kapel_journal::read_all(&path).unwrap().events
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    const VERSION: Version = Version {
        major: 0,
        minor: 1,
        patch: 0,
    };

    pub(crate) fn release(kind: &str, project: &str, version: &str) -> Value {
        let data = json!({"project": project, "version": version});
        json!({"seq": 1, "kind": kind, "project": project, "who": {"role": "program"}, "data": data})
    }

    /// An owner's word as the writer records it: the event names no project of its own.
    pub(crate) fn word(text: &str, at_ms: u64) -> Value {
        let subject = json!({"project": "p", "target": "0.1.0"});
        let data = json!({"kind": "version", "text": text, "subject": subject, "at_ms": at_ms, "verdict": "yes"});
        json!({"seq": 1, "kind": "owner_word", "project": "", "who": {"role": "owner"}, "data": data})
    }

    #[test]
    fn the_first_release_is_found_at_its_position() {
        let released = release("version_released", "p", "0.1.0");
        let events = journaled("found", &[word("yes", 1), released.clone(), released]);
        assert_eq!(release_position(&events, "p", VERSION), Some(1));
    }

    #[test]
    fn another_project_version_or_a_decline_is_no_release() {
        let events = [
            release("version_released", "q", "0.1.0"),
            release("version_released", "p", "0.1.1"),
            release("version_declined", "p", "0.1.0"),
        ];
        assert_eq!(release_position(&journaled("none", &events), "p", VERSION), None);
    }

    #[test]
    fn the_latest_word_by_position_wins_whatever_its_time() {
        let events = journaled("latest", &[word("first", 9), word("second", 2)]);
        let latest = latest_version_word(&events, "p", VERSION).unwrap();
        assert_eq!((latest.text.as_str(), latest.at_ms), ("second", 2));
        let before = latest_version_word(&events[..1], "p", VERSION).unwrap();
        assert_eq!(before.text, "first");
    }

    #[test]
    fn other_words_are_skipped() {
        let changed = |pointer: &str, value: &str| {
            let mut event = word("other", 9);
            *event.pointer_mut(pointer).unwrap() = json!(value);
            event
        };
        let others = [
            changed("/data/kind", "view"),
            changed("/data/subject/project", "q"),
            changed("/data/subject/target", "0.1.1"),
            changed("/who/role", "center"),
            changed("/kind", "note"),
            changed("/data/subject", "unreadable"),
        ];
        let mut events = vec![word("kept", 1)];
        events.extend(others.clone());
        let found = latest_version_word(&journaled("kept", &events), "p", VERSION);
        assert_eq!(found.map(|w| w.text), Some("kept".to_string()));
        assert_eq!(latest_version_word(&journaled("others", &others), "p", VERSION), None);
    }
}
