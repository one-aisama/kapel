//! Journal writing: JSONL, append only, time set by the journal, flush to disk after every line.

use crate::chain;
use crate::event::{Event, Recorded};
use crate::secrets::Secrets;
use std::fs::{File, OpenOptions};
use std::io::Write;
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

impl Journal {
    /// Opens (creating if missing) the file for appending only.
    pub fn open(path: &Path) -> Result<Self, JournalError> {
        Self::open_with_secrets(path, Secrets::default())
    }

    /// Like `open`; secret values are replaced by `secret:<name>` in every event field (R-102).
    pub fn open_with_secrets(path: &Path, secrets: Secrets) -> Result<Self, JournalError> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let data = std::fs::read(path)?;
        let complete = data
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(&data[..0], |i| &data[..i]);
        let prev = match complete.rsplit(|b| *b == b'\n').next() {
            Some(line) if !line.is_empty() => chain::fingerprint(line),
            _ => chain::GENESIS.to_owned(),
        };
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

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("kapel-journal-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn two_events_two_lines_in_order_with_nondecreasing_time() {
        let path = tmp("order").join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let a = j.append(ev(1)).unwrap();
        let b = j.append(ev(2)).unwrap();
        assert!(b.at_ms() >= a.at_ms() && a.at_ms() > 0);
        drop(j);
        let text = std::fs::read_to_string(&path).unwrap();
        let rows: Vec<_> = text
            .lines()
            .map(|l| parse_stored(&chain::detach(l).unwrap().1).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].event().seq, rows[1].event().seq), (1, 2));
        assert_eq!(rows[0].at_ms(), a.at_ms());
    }

    #[test]
    fn reopen_appends_and_clock_going_back_does_not_decrease_time() {
        let path = tmp("reopen").join("j.jsonl");
        Journal::open(&path).unwrap().append(ev(1)).unwrap();
        let mut j = Journal::open(&path).unwrap();
        j.last_ms = u64::MAX - 1;
        assert_eq!(j.append(ev(2)).unwrap().at_ms(), u64::MAX - 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 2);
    }

    #[test]
    fn secret_value_replaced_in_data_and_reason_and_absent_from_file() {
        let path = tmp("secret").join("j.jsonl");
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
    fn unavailable_location_is_an_error() {
        let path = tmp("bad").join("no-such-dir").join("j.jsonl");
        assert!(matches!(Journal::open(&path), Err(JournalError::Io(_))));
    }
}
