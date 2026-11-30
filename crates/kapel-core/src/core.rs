//! Core state: the journal opened, its events read, and the unit list rebuilt from them.

use crate::protocol::{Response, UnitView};
use kapel_journal::{Event, Journal, JournalError, ReadError, Recorded, State, read_all};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Why the core cannot start or record.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("cannot read the journal: {0}")]
    Read(#[from] ReadError),
    #[error("cannot write the journal: {0}")]
    Write(#[from] JournalError),
    #[error("the journal's last seq is the maximum; no next seq exists")]
    SeqExhausted,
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
        if outcome.events.last().is_some_and(|r| r.event().seq == u64::MAX) {
            return Err(CoreError::SeqExhausted);
        }
        Ok(Self {
            journal: Journal::open(path)?,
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
    pub fn next_seq(&self) -> Result<u64, CoreError> {
        self.events
            .last()
            .map_or(Some(1), |r| r.event().seq.checked_add(1))
            .ok_or(CoreError::SeqExhausted)
    }

    /// Appends an event to the journal and to the in-memory copy.
    pub fn append(&mut self, event: Event) -> Result<&Recorded, CoreError> {
        let rec = self.journal.append(event)?;
        self.events.push(rec);
        Ok(&self.events[self.events.len() - 1])
    }

    /// All units named by events, sorted by id, rebuilt from the recorded events.
    pub fn units(&self) -> Vec<UnitView> {
        let state = State::from_events(&self.events);
        let ids: BTreeSet<&String> = self.events.iter().filter_map(|r| r.event().unit.as_ref()).collect();
        ids.into_iter()
            .map(|id| UnitView {
                id: id.clone(),
                status: state.status(id),
                last_move_ms: state.last_move_ms(id).unwrap_or(0),
            })
            .collect()
    }

    pub fn handle_state(&self) -> Response {
        Response::State { units: self.units() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_model::UnitStatus;
    use serde_json::json;
    use std::io::Write;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn ev(seq: u64) -> Result<Event, serde_json::Error> {
        serde_json::from_value(json!({"seq": seq, "kind": "note", "project": "kapel", "who": {"role": "program"}}))
    }

    fn unit_ev(seq: u64, kind: &str, unit: &str, status: Option<&str>) -> Result<Event, serde_json::Error> {
        let mut v = json!({"seq": seq, "kind": kind, "project": "kapel", "who": {"role": "program"}, "unit": unit});
        if let Some(s) = status {
            v["data"] = json!({"status": s});
        }
        serde_json::from_value(v)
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
        assert_eq!(core.next_seq()?, 1);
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
        assert_eq!(core.next_seq()?, 2);
        core.append(ev(2)?)?;
        drop(core);
        let core = Core::open(&path)?;
        assert!(!core.torn_tail());
        assert_eq!(core.next_seq()?, 3);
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
        assert!(matches!(
            Core::open(&path),
            Err(CoreError::Read(ReadError::Chain { .. }))
        ));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn empty_journal_has_no_units() -> R {
        let dir = tmp("nounits")?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        assert!(core.units().is_empty());
        assert_eq!(core.handle_state(), Response::State { units: vec![] });
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn units_survive_reopen_and_agree_with_state() -> R {
        let dir = tmp("reopen")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        core.append(unit_ev(1, "status", "U-2", Some("running"))?)?;
        core.append(unit_ev(2, "status", "U-1", Some("running"))?)?;
        core.append(unit_ev(3, "status", "U-2", Some("done"))?)?;
        core.append(unit_ev(4, "note", "U-3", None)?)?;
        assert_eq!(core.next_seq()?, 5);
        assert_eq!(core.events, read_all(&path)?.events);
        let before = core.units();
        drop(core);
        let core = Core::open(&path)?;
        assert_eq!(core.units(), before);
        assert_eq!(core.next_seq()?, 5);
        let ids: Vec<&str> = before.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids, ["U-1", "U-2", "U-3"]);
        let state = State::from_file(&path)?;
        for u in &before {
            assert_eq!(state.status(&u.id), u.status);
            assert_eq!(state.last_move_ms(&u.id), Some(u.last_move_ms));
        }
        assert_eq!(before[1].status, Some(UnitStatus::Done));
        assert_eq!(before[2].status, None);
        assert_eq!(core.handle_state(), Response::State { units: before });
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn last_seq_at_maximum_is_refused() -> R {
        let dir = tmp("maxseq")?;
        let path = dir.join("j.jsonl");
        Core::open(&path)?.append(ev(u64::MAX)?)?;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"{\"seq\":")?;
        let before = std::fs::read(&path)?;
        assert!(matches!(Core::open(&path), Err(CoreError::SeqExhausted)));
        assert_eq!(std::fs::read(&path)?, before);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
