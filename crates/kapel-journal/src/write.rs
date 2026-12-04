//! Journal writing: JSONL, append only, time set by the journal, flush to disk after every line.

use crate::chain;
use crate::event::{Event, Recorded};
use crate::read::parse_line;
use crate::secrets::Secrets;
use crate::stamp::Stamps;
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
    #[error("an earlier journal write failed; reopen the journal before writing again")]
    Unusable,
}

/// Append-only journal file: one JSON line per event.
#[derive(Debug)]
pub struct Journal {
    file: File,
    last_ms: u64,
    /// Fingerprint of the last complete line (`GENESIS` for an empty journal).
    prev: String,
    secrets: Secrets,
    stamps: Stamps,
    /// Encoded events of the open batch, not yet written; `None` when no batch is open.
    staged: Option<Vec<serde_json::Value>>,
    /// A write failed: the file may hold lines that `prev` does not cover; only `open` repairs it.
    write_failed: bool,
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
/// and returns the bytes of the lines kept.
fn repair_tail<'a>(file: &mut File, data: &'a [u8]) -> Result<&'a [u8], JournalError> {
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
    Ok(kept)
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
        let kept = repair_tail(&mut fixer, &data)?;
        let prev = last_fingerprint(kept);
        let stamps = Stamps::from_journal(kept);
        drop(fixer);
        let file = OpenOptions::new().append(true).open(path)?;
        Ok(Self {
            file,
            last_ms: 0,
            prev,
            secrets,
            stamps,
            staged: None,
            write_failed: false,
        })
    }

    /// Refuses writing once a write has failed.
    fn check_usable(&self) -> Result<(), JournalError> {
        if self.write_failed {
            return Err(JournalError::Unusable);
        }
        Ok(())
    }

    /// Stamps the event (UTC ms, never decreasing), appends one line, flushes to disk.
    /// While a batch is open the event is only kept in memory until `commit_batch`.
    pub fn append(&mut self, event: Event) -> Result<Recorded, JournalError> {
        self.check_usable()?;
        let at_ms = now_ms().max(self.last_ms);
        let mut event = if self.secrets.is_empty() {
            event
        } else {
            let mut v = serde_json::to_value(&event)?;
            self.secrets.scrub(&mut v);
            serde_json::from_value(v)?
        };
        // After scrubbing: the stamps must match what a reopen reads from the file.
        let times = self.stamps.stamp(&mut event, at_ms);
        let recorded = Recorded::stamp(event, at_ms).timed(times);
        let encoded = serde_json::to_value(&recorded)?;
        match &mut self.staged {
            Some(staged) => staged.push(encoded),
            None => {
                self.write_lines(vec![encoded])?;
                self.stamps.keep();
            }
        }
        self.last_ms = at_ms;
        Ok(recorded)
    }

    /// Opens a batch; a batch left open earlier is discarded.
    pub fn begin_batch(&mut self) {
        self.rollback_batch();
        self.staged = Some(Vec::new());
    }

    /// Writes the open batch all-or-nothing and closes it, whether the write succeeds or not.
    pub fn commit_batch(&mut self) -> Result<(), JournalError> {
        let staged = self.staged.take();
        self.check_usable()?;
        if let Some(staged) = staged {
            self.write_lines(staged)?;
        }
        self.stamps.keep();
        Ok(())
    }

    /// Discards the open batch; the file and the chain head stay as they were.
    pub fn rollback_batch(&mut self) {
        self.staged = None;
        self.stamps.undo();
    }

    /// Appends the events as one batch; if any of them cannot be encoded, nothing is written.
    pub fn append_batch(&mut self, events: Vec<Event>) -> Result<Vec<Recorded>, JournalError> {
        self.begin_batch();
        let staged: Result<Vec<_>, _> = events.into_iter().map(|e| self.append(e)).collect();
        match staged {
            Ok(recorded) => {
                self.commit_batch()?;
                Ok(recorded)
            }
            Err(error) => {
                self.rollback_batch();
                Err(error)
            }
        }
    }

    /// Chains the events into lines ("more" on all but the last), writes them at once, flushes
    /// to disk, and only then moves the chain head.
    fn write_lines(&mut self, events: Vec<serde_json::Value>) -> Result<(), JournalError> {
        if events.is_empty() {
            return Ok(());
        }
        let count = events.len();
        let mut prev = self.prev.clone();
        let mut lines = String::new();
        for (i, event) in events.into_iter().enumerate() {
            let mut json = chain::attach(event, &prev);
            if i + 1 < count {
                json["more"] = true.into();
            }
            let line = serde_json::to_string(&json)?;
            prev = chain::fingerprint(line.as_bytes());
            lines.push_str(&line);
            lines.push('\n');
        }
        // Stays set if any of the three steps returns early.
        self.write_failed = true;
        self.file.write_all(lines.as_bytes())?;
        self.file.flush()?;
        self.file.sync_data()?;
        self.write_failed = false;
        self.prev = prev;
        Ok(())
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
    fn staged_events_are_written_only_by_commit_and_the_chain_verifies() {
        let dir = tmp("batch");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        j.append(ev(1)).unwrap();
        let before = std::fs::read(&path).unwrap();
        j.begin_batch();
        j.append(ev(2)).unwrap();
        j.append(ev(3)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        j.commit_batch().unwrap();
        let seqs = || -> Vec<u64> {
            let out = crate::read::read_all(&path).unwrap();
            out.events.iter().map(|r| r.event().seq).collect()
        };
        assert_eq!(seqs(), [1, 2, 3]);
        j.append(ev(4)).unwrap();
        assert_eq!(seqs(), [1, 2, 3, 4]);
    }

    #[test]
    fn rollback_leaves_the_file_bytes_unchanged() {
        let dir = tmp("rollback");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        j.append(ev(1)).unwrap();
        let before = std::fs::read(&path).unwrap();
        j.begin_batch();
        j.append(ev(2)).unwrap();
        j.rollback_batch();
        j.commit_batch().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        j.append(ev(3)).unwrap();
        assert_eq!(crate::read::read_all(&path).unwrap().events.len(), 2);
    }

    #[test]
    fn committed_batch_cut_before_its_last_line_reads_as_none_of_it() {
        let dir = tmp("cut");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        assert_eq!(j.append_batch(vec![ev(1), ev(2), ev(3)]).unwrap().len(), 3);
        drop(j);
        let text = std::fs::read_to_string(&path).unwrap();
        let kept: String = text.split_inclusive('\n').take(2).collect();
        std::fs::write(&path, kept).unwrap();
        let out = crate::read::read_all(&path).unwrap();
        assert!(out.events.is_empty() && out.torn_tail);
    }

    #[test]
    fn failed_write_refuses_append_and_commit_until_reopen() {
        for batch in [false, true] {
            let dir = tmp(if batch { "failbatch" } else { "failone" });
            let path = dir.join("j.jsonl");
            let mut j = Journal::open(&path).unwrap();
            j.append(ev(1)).unwrap();
            let before = std::fs::read(&path).unwrap();
            // A read-only handle makes the real write fail.
            j.file = File::open(&path).unwrap();
            let failed = if batch {
                j.append_batch(vec![ev(2), ev(3)]).map(drop)
            } else {
                j.append(ev(2)).map(drop)
            };
            assert!(matches!(failed, Err(JournalError::Io(_))));
            // The handle works again: only the earlier failure makes the journal refuse.
            j.file = OpenOptions::new().append(true).open(&path).unwrap();
            assert!(matches!(j.append(ev(4)), Err(JournalError::Unusable)));
            assert!(matches!(j.commit_batch(), Err(JournalError::Unusable)));
            j.begin_batch();
            assert!(matches!(j.append(ev(4)), Err(JournalError::Unusable)));
            assert!(matches!(j.commit_batch(), Err(JournalError::Unusable)));
            assert!(matches!(j.append_batch(Vec::new()), Err(JournalError::Unusable)));
            assert_eq!(std::fs::read(&path).unwrap(), before);
            drop(j);
            Journal::open(&path).unwrap().append(ev(4)).unwrap();
            assert_eq!(crate::read::read_all(&path).unwrap().events.len(), 2);
        }
    }

    #[test]
    fn empty_batch_commits_and_leaves_the_file_unchanged() {
        let dir = tmp("empty");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        j.append(ev(1)).unwrap();
        let before = std::fs::read(&path).unwrap();
        j.begin_batch();
        j.commit_batch().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn batch_of_one_event_is_stored_without_the_more_field() {
        let dir = tmp("single");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        j.append_batch(vec![ev(1)]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let line: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert!(line.get("more").is_none());
    }

    #[test]
    fn unavailable_location_is_an_error() {
        let dir = tmp("bad");
        let path = dir.join("no-such-dir").join("j.jsonl");
        assert!(matches!(Journal::open(&path), Err(JournalError::Io(_))));
    }
}
