//! Journal writing: JSONL, append only, time set by the journal, flush to disk after every line.

use crate::chain;
use crate::event::{Event, Recorded};
use crate::read::parse_line;
use crate::secrets::Secrets;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Journal write failure; never swallowed (R-118).
#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    #[error("journal I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("cannot encode event: {0}")]
    Encode(#[from] serde_json::Error),
}

/// Append-only journal file: one JSON line per event.
#[derive(Debug)]
pub struct Journal {
    file: File,
    last_ms: u64,
    /// Fingerprint of the last complete line (`GENESIS` for an empty journal).
    prev: String,
    secrets: Secrets,
}

fn now_ms() -> u64 {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    u64::try_from(ms).unwrap_or(u64::MAX)
}

/// Splits the last line (without its newline) off the bytes: what is before it, and the line.
fn split_last(data: &[u8]) -> Option<(&[u8], &[u8])> {
    if data.is_empty() {
        return None;
    }
    let body = data.strip_suffix(b"\n").unwrap_or(data);
    let start = body.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let (before, line) = body.split_at(start);
    Some((before, line))
}

/// Fingerprint of the last line (`GENESIS` when there is none).
fn last_fingerprint(data: &[u8]) -> String {
    match split_last(data) {
        Some((_, line)) if !line.is_empty() => chain::fingerprint(line),
        _ => chain::GENESIS.to_owned(),
    }
}

/// Drops the lines of an unfinished batch from the end. A line that breaks the chain is kept,
/// so that reading still reports it.
fn without_unfinished_batch(mut data: &[u8]) -> &[u8] {
    while let Some((before, line)) = split_last(data) {
        match parse_line(line) {
            Ok((prev, true, _)) if prev == last_fingerprint(before) => data = before,
            _ => break,
        }
    }
    data
}

/// Cuts an unparsable last fragment and an unfinished batch, makes the file end with a newline
/// and returns the fingerprint of its last line.
fn repair_tail(file: &mut File, data: &[u8]) -> Result<String, JournalError> {
    let cut = data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let (head, tail) = data.split_at(cut);
    let whole = if parse_line(tail).is_ok() { data } else { head };
    let kept = without_unfinished_batch(whole);
    if kept.len() < data.len() {
        file.set_len(u64::try_from(kept.len()).unwrap_or(u64::MAX))?;
        file.sync_data()?;
    } else if !kept.is_empty() && !kept.ends_with(b"\n") {
        file.seek(SeekFrom::End(0))?;
        file.write_all(b"\n")?;
        file.sync_data()?;
    }
    Ok(last_fingerprint(kept))
}

impl Journal {
    /// Opens (creating if missing) the file for appending only.
    pub fn open(path: &Path) -> Result<Self, JournalError> {
        Self::open_with_secrets(path, Secrets::default())
    }

    /// Like `open`; secret values are replaced by `secret:<name>` in every event field (R-102).
    pub fn open_with_secrets(path: &Path, secrets: Secrets) -> Result<Self, JournalError> {
        // Cutting the tail needs a handle that is not append-only (Windows cannot move the end
        // of the file through an append handle); it is closed before the append handle opens.
        let mut fixer = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
        let data = std::fs::read(path)?;
        let prev = repair_tail(&mut fixer, &data)?;
        drop(fixer);
        let file = OpenOptions::new().append(true).open(path)?;
        Ok(Self {
            file,
            last_ms: 0,
            prev,
            secrets,
        })
    }

    /// Stamps the event (UTC ms, never decreasing), appends one line, flushes to disk.
    pub fn append(&mut self, event: Event) -> Result<Recorded, JournalError> {
        let at_ms = now_ms().max(self.last_ms);
        let event = if self.secrets.is_empty() {
            event
        } else {
            let mut v = serde_json::to_value(&event)?;
            self.secrets.scrub(&mut v);
            serde_json::from_value(v)?
        };
        let recorded = Recorded::stamp(event, at_ms);
        let json = chain::attach(serde_json::to_value(&recorded)?, &self.prev);
        let mut line = serde_json::to_string(&json)?;
        let next_prev = chain::fingerprint(line.as_bytes());
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        self.file.flush()?;
        self.file.sync_data()?;
        self.last_ms = at_ms;
        self.prev = next_prev;
        Ok(recorded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::parse_stored;

    fn ev(seq: u64) -> Event {
        let v = serde_json::json!({"seq": seq, "kind": "k", "project": "kapel", "who": {"role": "program"}});
        serde_json::from_value(v).unwrap()
    }

    fn tmp(name: &str) -> crate::testdir::TestDir {
        crate::testdir::TestDir::new("journal", name)
    }

    #[test]
    fn two_events_two_lines_in_order_with_nondecreasing_time() {
        let dir = tmp("order");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let a = j.append(ev(1)).unwrap();
        let b = j.append(ev(2)).unwrap();
        assert!(b.at_ms() >= a.at_ms() && a.at_ms() > 0);
        drop(j);
        let text = std::fs::read_to_string(&path).unwrap();
        let rows: Vec<_> = text
            .lines()
            .map(|l| parse_stored(&chain::detach(l).unwrap().2).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].event().seq, rows[1].event().seq), (1, 2));
        assert_eq!(rows[0].at_ms(), a.at_ms());
    }

    #[test]
    fn reopen_appends_and_clock_going_back_does_not_decrease_time() {
        let dir = tmp("reopen");
        let path = dir.join("j.jsonl");
        Journal::open(&path).unwrap().append(ev(1)).unwrap();
        let mut j = Journal::open(&path).unwrap();
        j.last_ms = u64::MAX - 1;
        assert_eq!(j.append(ev(2)).unwrap().at_ms(), u64::MAX - 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 2);
    }

    #[test]
    fn secret_value_replaced_in_data_and_reason_and_absent_from_file() {
        let dir = tmp("secret");
        let path = dir.join("j.jsonl");
        let secrets = Secrets::new([("api_key", "s3cr3t-value")]);
        let mut j = Journal::open_with_secrets(&path, secrets).unwrap();
        let mut e = ev(1);
        e.data = Some(serde_json::json!({"reason": "failed with s3cr3t-value", "x": ["s3cr3t-value"]}));
        e.unit = Some("u-s3cr3t-value".into());
        let rec = j.append(e).unwrap();
        assert_eq!(rec.event().unit.as_deref(), Some("u-secret:api_key"));
        drop(j);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("s3cr3t-value").count(), 0);
        assert!(text.contains("secret:api_key"));
        assert!(text.contains("failed with secret:api_key"));
    }

    #[test]
    fn torn_fragment_is_cut_before_append_and_chain_verifies() {
        let dir = tmp("torn");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        j.append(ev(1)).unwrap();
        j.append(ev(2)).unwrap();
        drop(j);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("{\"at_ms\":5,\"seq\":3,\"ki");
        std::fs::write(&path, text).unwrap();
        Journal::open(&path).unwrap().append(ev(3)).unwrap();
        let out = crate::read::read_all(&path).unwrap();
        assert!(!out.torn_tail);
        let seqs: Vec<u64> = out.events.iter().map(|r| r.event().seq).collect();
        assert_eq!(seqs, [1, 2, 3]);
    }

    #[test]
    fn complete_last_record_without_newline_gets_one() {
        let dir = tmp("nonl");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        j.append(ev(1)).unwrap();
        j.append(ev(2)).unwrap();
        drop(j);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.trim_end_matches('\n')).unwrap();
        Journal::open(&path).unwrap().append(ev(3)).unwrap();
        let out = crate::read::read_all(&path).unwrap();
        assert!(!out.torn_tail);
        assert_eq!(out.events.len(), 3);
    }

    #[test]
    fn file_ending_with_newline_is_not_touched_by_open() {
        let dir = tmp("clean");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        j.append(ev(1)).unwrap();
        drop(j);
        let before = std::fs::read(&path).unwrap();
        drop(Journal::open(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn unavailable_location_is_an_error() {
        let dir = tmp("bad");
        let path = dir.join("no-such-dir").join("j.jsonl");
        assert!(matches!(Journal::open(&path), Err(JournalError::Io(_))));
    }
}
