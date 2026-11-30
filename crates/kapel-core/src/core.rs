//! Core state: the journal opened and its recorded events read; a tampered journal is refused.

use kapel_journal::{Event, Journal, JournalError, ReadError, Recorded, read_all};
use std::path::{Path, PathBuf};

/// Why the core cannot start or record.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("cannot read the journal: {0}")]
    Read(#[from] ReadError),
    #[error("cannot write the journal: {0}")]
    Write(#[from] JournalError),
}

/// The core: the open journal and everything recorded in it.
#[derive(Debug)]
pub struct Core {
    journal: Journal,
    path: PathBuf,
    events: Vec<Recorded>,
    torn_tail: bool,
}

impl Core {
    /// Creates the journal if missing, reads it whole and opens the writer.
    /// A corrupt line or a broken chain is an error: the core does not start.
    /// A torn last line is skipped and remembered; the journal open repairs it before any append.
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        drop(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(JournalError::from)?,
        );
        let outcome = read_all(path)?;
        let journal = Journal::open(path)?;
        Ok(Self {
            journal,
            path: path.to_path_buf(),
            events: outcome.events,
            torn_tail: outcome.torn_tail,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The last line was cut by a crash and skipped at start.
    pub fn torn_tail(&self) -> bool {
        self.torn_tail
    }

    /// Seq for the next event: last seq + 1, or 1 for an empty journal.
    pub fn next_seq(&self) -> u64 {
        self.events.last().map_or(1, |r| r.event().seq + 1)
    }

    /// Appends an event to the journal and to the in-memory copy.
    pub fn append(&mut self, event: Event) -> Result<&Recorded, CoreError> {
        let rec = self.journal.append(event)?;
        self.events.push(rec);
        Ok(&self.events[self.events.len() - 1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn ev(seq: u64) -> Result<Event, serde_json::Error> {
        serde_json::from_value(
            serde_json::json!({"seq": seq, "kind": "note", "project": "kapel", "who": {"role": "program"}}),
        )
    }

    fn tmp(name: &str) -> Result<PathBuf, std::io::Error> {
        let dir = std::env::temp_dir().join(format!("kapel-core-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    #[test]
    fn empty_journal_gives_next_seq_one() -> R {
        let dir = tmp("empty")?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        assert!(!core.torn_tail());
        assert_eq!(core.next_seq(), 1);
        assert!(core.path().ends_with("j.jsonl"));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn torn_tail_is_skipped_flagged_and_gone_after_append() -> R {
        let dir = tmp("torn")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        core.append(ev(1)?)?;
        drop(core);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"{\"seq\":2,\"ki")?;
        let mut core = Core::open(&path)?;
        assert!(core.torn_tail());
        assert_eq!(core.next_seq(), 2);
        core.append(ev(2)?)?;
        drop(core);
        let core = Core::open(&path)?;
        assert!(!core.torn_tail());
        assert_eq!(core.next_seq(), 3);
        assert_eq!(read_all(&path)?.events.len(), 2);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn changed_middle_line_refuses_to_start() -> R {
        let dir = tmp("tamper")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        for seq in 1..=3 {
            core.append(ev(seq)?)?;
        }
        drop(core);
        let text = std::fs::read_to_string(&path)?;
        std::fs::write(&path, text.replacen("note", "nope", 1))?;
        assert!(matches!(Core::open(&path), Err(CoreError::Read(_))));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
