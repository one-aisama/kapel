//! Test-only journal helper: writes events to a real journal and reads them back.

use kapel_journal::{Event, Journal, Recorded, read_all};
use std::path::PathBuf;
use std::time::Duration;

/// Kind, project, run and device of one event to append.
pub(crate) type Given<'a> = (&'a str, &'a str, Option<&'a str>, Option<&'a str>);

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Appends the events to a journal in a temp folder named after `name` and returns all events read back.
/// It waits 2 ms before each append, so every event has a later time than the one before it.
pub(crate) fn recorded(name: &str, events: &[Given<'_>]) -> Vec<Recorded> {
    let envelopes = events.iter().map(|&(kind, project, run, device)| {
        serde_json::json!({
            "kind": kind, "project": project, "run": run, "device": device,
            "who": {"role": "program"},
        })
    });
    appended(name, envelopes.collect())
}

/// Like `recorded`, for events given as JSON envelopes without `seq`, which is set here.
pub(crate) fn appended(name: &str, envelopes: Vec<serde_json::Value>) -> Vec<Recorded> {
    let dir = TempDir(std::env::temp_dir().join(format!("kapel-metrics-{}-{name}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(&dir.0).unwrap();
    let path = dir.0.join("journal.jsonl");
    let mut journal = Journal::open(&path).unwrap();
    for (seq, mut envelope) in (1u64..).zip(envelopes) {
        envelope["seq"] = seq.into();
        std::thread::sleep(Duration::from_millis(2));
        journal
            .append(serde_json::from_value::<Event>(envelope).unwrap())
            .unwrap();
    }
    read_all(&path).unwrap().events
}
