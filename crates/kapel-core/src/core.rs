//! Core state: the journal opened, its events read, and the unit list rebuilt from them.

use crate::failures::core_started_after;
use crate::protocol::{Response, UnitView};
use kapel_journal::{Event, Journal, JournalError, KAPEL_WIDE, ReadError, Recorded, Secrets, State, Who, read_all};
use kapel_model::Role;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Why the core cannot start or record.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("cannot read the journal: {0}")]
    Read(#[from] ReadError),
    #[error("cannot write the journal: {0}")]
    Write(#[from] JournalError),
    #[error("the journal's last seq is the maximum; no next seq exists")]
    SeqExhausted,
    #[error("command names are 1-64 chars of a-z, 0-9 and _")]
    UnknownCommand,
    #[error("{0}")]
    JournalFault(String),
    #[error("an inner batch failed; the whole batch is rolled back")]
    BatchAborted,
}

/// Where the core appends events; the real one is the journal, tests use a fake.
pub(crate) trait EventSink: std::fmt::Debug + Send {
    fn append(&mut self, event: Event) -> Result<Recorded, JournalError>;
    /// Opens a fresh writer on the file: repairs a torn tail, takes the chain head from the file.
    fn reopen(&mut self, path: &Path) -> Result<(), JournalError>;
    /// The journal's staged batch. The defaults are for a sink that never stores an event.
    fn begin_batch(&mut self) {}
    fn commit_batch(&mut self) -> Result<(), JournalError> {
        Ok(())
    }
    fn rollback_batch(&mut self) {}
}

impl EventSink for Journal {
    fn append(&mut self, event: Event) -> Result<Recorded, JournalError> {
        Journal::append(self, event)
    }

    fn reopen(&mut self, path: &Path) -> Result<(), JournalError> {
        *self = Journal::open(path)?;
        Ok(())
    }

    fn begin_batch(&mut self) {
        Journal::begin_batch(self);
    }

    fn commit_batch(&mut self) -> Result<(), JournalError> {
        Journal::commit_batch(self)
    }

    fn rollback_batch(&mut self) {
        Journal::rollback_batch(self);
    }
}

/// A journal opened with secrets: a reopen keeps them, so scrubbing never stops (R-102).
struct SecretJournal {
    journal: Journal,
    pairs: Vec<(String, String)>,
}

impl std::fmt::Debug for SecretJournal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretJournal({} names)", self.pairs.len())
    }
}

impl EventSink for SecretJournal {
    fn append(&mut self, event: Event) -> Result<Recorded, JournalError> {
        self.journal.append(event)
    }

    fn reopen(&mut self, path: &Path) -> Result<(), JournalError> {
        self.journal = Journal::open_with_secrets(path, Secrets::new(self.pairs.clone()))?;
        Ok(())
    }

    fn begin_batch(&mut self) {
        self.journal.begin_batch();
    }

    fn commit_batch(&mut self) -> Result<(), JournalError> {
        self.journal.commit_batch()
    }

    fn rollback_batch(&mut self) {
        self.journal.rollback_batch();
    }
}

/// Positions in `events` by project and by (project, kind), for the first `covered` events.
#[derive(Debug, Default)]
struct EventIndex {
    covered: usize,
    by_project: HashMap<String, Vec<u32>>,
    by_kind: HashMap<(String, String), Vec<u32>>,
}

/// Kinds no case fold reads; `folded_events` leaves them out so the folds scan far fewer events.
pub const BULK_KINDS: [&str; 6] = [
    "test_outcome",
    "tool_call",
    "hook_callback",
    "assistant_text",
    "code_check",
    "gate_test_started",
];

/// The events whose kind is not in `BULK_KINDS`, in journal order.
fn without_bulk(events: &[Recorded]) -> Vec<Recorded> {
    events
        .iter()
        .filter(|r| !BULK_KINDS.contains(&r.event().kind.as_str()))
        .cloned()
        .collect()
}

/// The core: the open journal and everything recorded in it.
#[derive(Debug)]
pub struct Core {
    journal: Box<dyn EventSink>,
    journal_fault: Option<String>,
    path: PathBuf,
    events: Vec<Recorded>,
    /// `events` without `BULK_KINDS`; cut or rebuilt wherever `events` is truncated or replaced.
    folded: Vec<Recorded>,
    /// The (project, unit) keys of the first `.1` events; reset wherever events are truncated or replaced.
    unit_keys: RefCell<(BTreeSet<(String, String)>, usize)>,
    /// Events covered, positions in `events` by project and by (project, kind); reset like `unit_keys`.
    event_index: RefCell<EventIndex>,
    torn_tail: bool,
    /// `Some` while a batch is open; true once an inner batch has failed.
    batch: Option<bool>,
    /// What answers and pushed events are scrubbed of (R-102); empty unless opened with secrets.
    secrets: Arc<Secrets>,
}

impl Drop for Core {
    fn drop(&mut self) {
        kapel_journal::epoch::bump();
    }
}

impl Core {
    /// Creates the journal if missing, reads it whole and opens the writer.
    /// A corrupt line or a broken chain is an error: the core does not start.
    /// A torn last line is skipped and remembered; the journal open repairs it before any append.
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        Self::open_with_sink(path, |p| Ok(Box::new(Journal::open(p)?))).and_then(Self::started)
    }

    /// Like `open`, but without `core_started`; tests that count events or seqs use it.
    #[cfg(test)]
    pub(crate) fn open_quiet(path: &Path) -> Result<Self, CoreError> {
        Self::open_with_sink(path, |p| Ok(Box::new(Journal::open(p)?)))
    }

    /// Appends `core_started` once per open (R-116); the gap to the last `core_stopped` is the downtime.
    fn started(mut self) -> Result<Self, CoreError> {
        let last = self
            .events
            .iter()
            .rev()
            .map(|r| r.event().kind.as_str())
            .find(|k| matches!(*k, "core_started" | "core_stopped"));
        let unclean = last == Some("core_started");
        let event = core_started_after(self.torn_tail, unclean);
        self.record(event)?;
        Ok(self)
    }

    /// Like `open`; recorded events, answers and pushed events have the secret values (name, value) replaced (R-102).
    pub fn open_with_secrets(path: &Path, pairs: Vec<(String, String)>) -> Result<Self, CoreError> {
        let secrets = Arc::new(Secrets::new(pairs.clone()));
        let mut core = Self::open_with_sink(path, |p| {
            let journal = Journal::open_with_secrets(p, Secrets::new(pairs.clone()))?;
            Ok(Box::new(SecretJournal { journal, pairs }))
        })?;
        core.secrets = secrets;
        core.started()
    }

    pub(crate) fn secrets(&self) -> Arc<Secrets> {
        Arc::clone(&self.secrets)
    }

    /// `text` with the secret values replaced (R-102).
    pub(crate) fn scrub_text(&self, text: &str) -> String {
        let mut value = Value::String(text.to_owned());
        self.secrets.scrub(&mut value);
        value.as_str().unwrap_or_default().to_owned()
    }

    pub(crate) fn open_with_sink(
        path: &Path,
        make: impl FnOnce(&Path) -> Result<Box<dyn EventSink>, JournalError>,
    ) -> Result<Self, CoreError> {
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
        kapel_journal::epoch::bump();
        Ok(Self {
            journal: make(path)?,
            journal_fault: None,
            path: path.to_path_buf(),
            folded: without_bulk(&outcome.events),
            events: outcome.events,
            unit_keys: RefCell::default(),
            event_index: RefCell::default(),
            torn_tail: outcome.torn_tail,
            batch: None,
            secrets: Arc::default(),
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

    /// Events of every kind outside `BULK_KINDS`, in journal order; the input of the case folds.
    pub fn folded_events(&self) -> &[Recorded] {
        &self.folded
    }

    /// Events with seq greater than `seq`, in journal order.
    pub fn events_after(&self, seq: u64) -> &[Recorded] {
        let start = self.events.partition_point(|r| r.event().seq <= seq);
        self.events.get(start..).unwrap_or_default()
    }

    /// Events of one project, in journal order, from an index extended over the new events.
    pub fn events_of(&self, project: &str) -> Vec<&Recorded> {
        let index = self.indexed();
        let found = index.by_project.get(project).map(|v| self.at(v));
        found.unwrap_or_default()
    }

    /// Events of one project and kind, in journal order, from the same index.
    pub fn events_of_kind(&self, project: &str, kind: &str) -> Vec<&Recorded> {
        let index = self.indexed();
        let found = index
            .by_kind
            .get(&(project.to_string(), kind.to_string()))
            .map(|v| self.at(v));
        found.unwrap_or_default()
    }

    fn at(&self, positions: &[u32]) -> Vec<&Recorded> {
        positions.iter().filter_map(|&i| self.events.get(i as usize)).collect()
    }

    /// The event index, extended over the events it does not cover yet.
    fn indexed(&self) -> std::cell::RefMut<'_, EventIndex> {
        let mut index = self.event_index.borrow_mut();
        if index.covered > self.events.len() {
            *index = EventIndex::default();
        }
        for (i, r) in self.events.iter().enumerate().skip(index.covered) {
            let Ok(pos) = u32::try_from(i) else { break };
            let (project, kind) = (r.event().project.clone(), r.event().kind.clone());
            index.by_project.entry(project.clone()).or_default().push(pos);
            index.by_kind.entry((project, kind)).or_default().push(pos);
            index.covered = i + 1;
        }
        index
    }

    /// Appends an event to the journal and to the in-memory copy.
    /// While the fault is set nothing is written; `retry_journal` repairs the file first.
    pub fn append(&mut self, event: Event) -> Result<&Recorded, CoreError> {
        self.check_fault()?;
        self.write(event)
    }

    fn write(&mut self, event: Event) -> Result<&Recorded, CoreError> {
        let rec = self
            .journal
            .append(event)
            .inspect_err(|e| self.journal_fault = Some(e.to_string()))?;
        if !BULK_KINDS.contains(&rec.event().kind.as_str()) {
            self.folded.push(rec.clone());
        }
        self.events.push(rec);
        Ok(&self.events[self.events.len() - 1])
    }

    /// Sets the event's seq to the next one and appends it; the one place that appends with the fault rule.
    pub fn record(&mut self, mut event: Event) -> Result<&Recorded, CoreError> {
        event.seq = self.next_seq()?;
        self.append(event)
    }

    /// Runs `f` and commits everything it appends all-or-nothing (R-099, R-118); the events are
    /// visible in memory at once. An `Err` from `f` or a failed commit removes them again; a failed
    /// commit also sets the journal fault. With the fault set, `f` is not run.
    /// A batch inside a batch joins the outer one and only the outermost commits. An inner `Err`
    /// rolls the whole outer batch back, even if the outer closure swallows it: the outer batch then
    /// returns `BatchAborted`, or the fault error if an append failed.
    pub fn batch<T, E: From<CoreError>>(&mut self, f: impl FnOnce(&mut Core) -> Result<T, E>) -> Result<T, E> {
        self.check_fault()?;
        if self.batch.is_some() {
            return f(self).inspect_err(|_| self.batch = Some(true));
        }
        let (start, folded_start) = (self.events.len(), self.folded.len());
        self.journal.begin_batch();
        self.batch = Some(false);
        let result = f(self);
        let aborted = self.batch.take() == Some(true);
        let result = result.and_then(|value| {
            self.commit(aborted)?;
            Ok(value)
        });
        if result.is_err() {
            self.journal.rollback_batch();
            self.events.truncate(start);
            self.folded.truncate(folded_start);
            self.unit_keys.take();
            self.event_index.take();
            kapel_journal::epoch::bump();
        }
        result
    }

    fn commit(&mut self, aborted: bool) -> Result<(), CoreError> {
        self.check_fault()?;
        if aborted {
            return Err(CoreError::BatchAborted);
        }
        self.journal
            .commit_batch()
            .inspect_err(|e| self.journal_fault = Some(e.to_string()))?;
        Ok(())
    }

    fn check_fault(&self) -> Result<(), CoreError> {
        match &self.journal_fault {
            Some(fault) => Err(CoreError::JournalFault(fault.clone())),
            None => Ok(()),
        }
    }

    /// The message of the I/O error that closed the gate signal, if any (R-118).
    pub fn journal_fault(&self) -> Option<&str> {
        self.journal_fault.as_deref()
    }

    /// Sets the fault as a failed write does. Only the R-118 experiment of callers uses it.
    #[doc(hidden)]
    pub fn fail_journal_for_tests(&mut self, why: &str) {
        self.journal_fault = Some(why.to_string());
    }

    /// True while the journal is writable.
    pub fn gate_open(&self) -> bool {
        self.journal_fault.is_none()
    }

    fn new_event(&self, kind: &str, role: Role, unit: Option<String>, data: Value) -> Result<Event, CoreError> {
        let who = Who {
            role,
            session: None,
            env: None,
            model: None,
        };
        Ok(Event {
            seq: self.next_seq()?,
            kind: kind.to_string(),
            project: KAPEL_WIDE.to_string(),
            who,
            unit,
            attempt: None,
            run: None,
            device: None,
            commit: None,
            package_version: None,
            outcome: None,
            cause: None,
            data: Some(data),
        })
    }

    /// Records the owner's command (R-100); executing it is for later units.
    pub fn record_owner_command(&mut self, command: &str, args: &Value) -> Result<Recorded, CoreError> {
        let valid = (1..=64).contains(&command.len())
            && command
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid {
            return Err(CoreError::UnknownCommand);
        }
        let unit = args.get("unit").and_then(Value::as_str).map(str::to_string);
        let data = json!({"command": command, "args": args});
        let mut event = self.new_event("owner_command", Role::Owner, unit, data)?;
        if let Some(project) = args.get("project").and_then(Value::as_str) {
            event.project = project.to_string();
        }
        self.record(event).cloned()
    }

    /// With a fault set: reopens the writer (cuts a torn fragment), re-reads the file, then appends
    /// one `journal_recovered` event; success clears the fault. Without a fault it does nothing.
    /// Inside a batch it is refused: a reopen would drop the staged events.
    pub fn retry_journal(&mut self) -> Result<(), CoreError> {
        if self.journal_fault.is_none() {
            return Ok(());
        }
        if self.batch.is_some() {
            return self.check_fault();
        }
        self.journal.reopen(&self.path)?;
        self.events = read_all(&self.path)?.events;
        self.folded = without_bulk(&self.events);
        self.unit_keys.take();
        self.event_index.take();
        let event = self.new_event("journal_recovered", Role::Program, None, json!({}))?;
        self.write(event)?;
        self.journal_fault = None;
        Ok(())
    }

    /// All (project, unit) pairs named by events, sorted by project then id, rebuilt from the recorded events.
    pub fn units(&self) -> Vec<UnitView> {
        let state = State::shared(&self.events);
        let mut cache = self.unit_keys.borrow_mut();
        let (keys, covered) = &mut *cache;
        if *covered > self.events.len() {
            keys.clear();
            *covered = 0;
        }
        for r in &self.events[*covered..] {
            if let Some(unit) = r.event().unit.as_ref() {
                keys.insert((r.event().project.clone(), unit.clone()));
            }
        }
        *covered = self.events.len();
        keys.iter()
            .map(|(project, id)| UnitView {
                project: project.clone(),
                id: id.clone(),
                status: state.status_in(project, id),
                last_move_ms: state.last_move_ms_in(project, id).unwrap_or(0),
            })
            .collect()
    }

    pub fn handle_state(&self) -> Response {
        Response::State {
            units: self.units(),
            journal_fault: self.journal_fault.clone(),
        }
    }
}

/// A temp folder for one test; the guard deletes it on drop, even after a failed assert.
#[cfg(test)]
pub(crate) struct TmpDir(kapel_model::testdir::TestDir);

#[cfg(test)]
impl TmpDir {
    /// Makes a fresh empty folder named from `prefix` and `name`.
    pub(crate) fn new(prefix: &str, name: &str) -> Result<Self, std::io::Error> {
        kapel_model::testdir::TestDir::new(&format!("{prefix}-{name}")).map(Self)
    }
}

#[cfg(test)]
impl std::ops::Deref for TmpDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_model::UnitStatus;
    use serde_json::json;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};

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

    fn tmp(name: &str) -> Result<TmpDir, std::io::Error> {
        TmpDir::new("core", name)
    }

    /// What a failed append leaves in the file.
    #[derive(Debug, Clone, Copy)]
    enum Leave {
        Nothing,
        Partial,
        Complete,
    }

    /// Journal that fails on demand while the flag is set, after leaving `Leave` in the file.
    #[derive(Debug)]
    struct Flaky(Journal, Arc<AtomicBool>, PathBuf, Leave);

    impl EventSink for Flaky {
        fn append(&mut self, event: Event) -> Result<Recorded, JournalError> {
            if self.1.load(Ordering::SeqCst) {
                match self.3 {
                    Leave::Nothing => {}
                    Leave::Partial => std::fs::OpenOptions::new()
                        .append(true)
                        .open(&self.2)?
                        .write_all(b"{\"seq\":1,\"ki")?,
                    Leave::Complete => drop(self.0.append(event)?),
                }
                return Err(std::io::Error::other("disk full").into());
            }
            self.0.append(event)
        }

        fn reopen(&mut self, path: &Path) -> Result<(), JournalError> {
            if self.1.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("disk full").into());
            }
            EventSink::reopen(&mut self.0, path)
        }

        fn begin_batch(&mut self) {
            self.0.begin_batch();
        }

        fn commit_batch(&mut self) -> Result<(), JournalError> {
            if self.1.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("disk full").into());
            }
            self.0.commit_batch()
        }

        fn rollback_batch(&mut self) {
            self.0.rollback_batch();
        }
    }

    fn cmd(core: &mut Core, name: &str, args: Value) -> Result<Recorded, CoreError> {
        core.record_owner_command(name, &args)
    }

    #[test]
    fn command_is_recorded_as_owner_and_seq_is_continuous() -> R {
        let dir = tmp("cmd")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        let a = cmd(&mut core, "pause_2", json!({"unit": "U-1", "n": 1}))?;
        let b = cmd(&mut core, "resume", json!({"unit": 5}))?;
        assert_eq!((a.event().seq, b.event().seq), (1, 2));
        let e = a.event();
        assert_eq!(
            (e.kind.as_str(), e.who.role, e.unit.as_deref()),
            ("owner_command", Role::Owner, Some("U-1"))
        );
        assert_eq!(
            e.data,
            Some(json!({"command": "pause_2", "args": {"unit": "U-1", "n": 1}}))
        );
        assert!(e.who.session.is_none() && e.who.env.is_none() && e.who.model.is_none());
        assert_eq!(b.event().unit, None);
        let c = cmd(&mut core, "pause", json!({"project": "web"}))?;
        assert_eq!((e.project.as_str(), c.event().project.as_str()), (KAPEL_WIDE, "web"));
        assert_eq!(core.events, read_all(&path)?.events);
        Ok(())
    }

    #[test]
    fn bad_command_name_writes_nothing() -> R {
        let dir = tmp("badname")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        for bad in ["", "Pause", "a-b", "a b", "\u{43a}", &"x".repeat(65)] {
            assert!(matches!(cmd(&mut core, bad, json!({})), Err(CoreError::UnknownCommand)));
        }
        assert!(cmd(&mut core, &"x".repeat(64), json!({})).is_ok());
        assert_eq!(read_all(&path)?.events.len(), 1);
        Ok(())
    }

    #[test]
    fn reopen_keeps_secret_scrubbing() -> R {
        let dir = tmp("secrets")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_with_secrets(&path, vec![("api_key".into(), "s3cr3t-value".into())])?;
        core.journal.reopen(&path)?;
        cmd(&mut core, "run", json!({"note": "has s3cr3t-value inside"}))?;
        let text = std::fs::read_to_string(&path)?;
        assert!(text.contains("secret:api_key") && !text.contains("s3cr3t-value"));
        Ok(())
    }

    #[test]
    fn failed_append_closes_gate_until_retry_succeeds() -> R {
        for leave in [Leave::Nothing, Leave::Partial, Leave::Complete] {
            let dir = tmp("fault")?;
            let path = dir.join("j.jsonl");
            let fail = Arc::new(AtomicBool::new(false));
            let (f, p) = (fail.clone(), path.clone());
            let mut core = Core::open_with_sink(&path, move |q| Ok(Box::new(Flaky(Journal::open(q)?, f, p, leave))))?;
            assert!(core.gate_open());
            assert!(core.retry_journal().is_ok() && read_all(&path)?.events.is_empty());
            fail.store(true, Ordering::SeqCst);
            assert!(matches!(core.append(ev(1)?), Err(CoreError::Write(_))));
            assert!(!core.gate_open());
            let fault = core.journal_fault().map(str::to_string).unwrap_or_default();
            assert!(fault.contains("disk full"));
            let before = read_all(&path)?.events.len();
            assert!(matches!(core.append(ev(1)?), Err(CoreError::JournalFault(m)) if m == fault));
            assert!(matches!(cmd(&mut core, "pause", json!({})), Err(CoreError::JournalFault(m)) if m == fault));
            assert_eq!(read_all(&path)?.events.len(), before);
            assert!(matches!(core.retry_journal(), Err(CoreError::Write(_))));
            assert!(!core.gate_open());
            assert!(matches!(
                core.handle_state(),
                Response::State { journal_fault: Some(m), .. } if m.contains("disk full")
            ));
            fail.store(false, Ordering::SeqCst);
            core.retry_journal()?;
            assert!(core.gate_open());
            assert_eq!(core.journal_fault(), None);
            assert_eq!(read_all(&path)?.events.len(), before + 1);
            assert_eq!(
                core.events.last().map(|r| r.event().kind.as_str()),
                Some("journal_recovered")
            );
            assert_eq!(core.events.last().map(|r| r.event().project.as_str()), Some(KAPEL_WIDE));
            let seqs: Vec<u64> = read_all(&path)?.events.iter().map(|r| r.event().seq).collect();
            assert_eq!(seqs.last(), Some(&(seqs.len() as u64)));
            assert_eq!(core.next_seq()?, seqs.len() as u64 + 1);
            assert_eq!(Core::open_quiet(&path)?.next_seq()?, core.next_seq()?);
        }
        Ok(())
    }

    #[test]
    fn retry_journal_rebuilds_folded_events_from_the_file() -> R {
        let dir = tmp("foldedretry")?;
        let path = dir.join("j.jsonl");
        let fail = Arc::new(AtomicBool::new(false));
        let (f, p) = (fail.clone(), path.clone());
        let mut core = Core::open_with_sink(&path, move |q| {
            Ok(Box::new(Flaky(Journal::open(q)?, f, p, Leave::Complete)))
        })?;
        core.append(unit_ev(1, "status", "U-1", None)?)?;
        core.append(unit_ev(2, "tool_call", "U-1", None)?)?;
        fail.store(true, Ordering::SeqCst);
        assert!(core.append(unit_ev(3, "note", "U-1", None)?).is_err());
        fail.store(false, Ordering::SeqCst);
        core.retry_journal()?;
        assert_eq!(core.folded_events(), without_bulk(core.events_after(0)));
        assert_eq!((core.events_after(0).len(), core.folded_events().len()), (4, 3));
        Ok(())
    }

    #[test]
    fn batch_events_are_visible_at_once_and_survive_reopen() -> R {
        let dir = tmp("batch")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        core.batch(|c| {
            c.append(unit_ev(1, "status", "U-1", Some("running"))?)?;
            assert_eq!((c.events_after(0).len(), c.next_seq()?, c.units().len()), (1, 2, 1));
            c.batch(|c| cmd(c, "pause", json!({})))?;
            assert!(read_all(&path)?.events.is_empty());
            Ok::<_, Box<dyn std::error::Error>>(())
        })?;
        assert_eq!(core.events.len(), 2);
        assert_eq!(Core::open_quiet(&path)?.events, core.events);
        Ok(())
    }

    #[test]
    fn failed_batch_leaves_file_and_memory_unchanged() -> R {
        let dir = tmp("batcherr")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        cmd(&mut core, "run", json!({}))?;
        let (events, file) = (core.events.clone(), std::fs::read(&path)?);
        let own = core.batch(|c| {
            cmd(c, "pause", json!({}))?;
            Err::<(), _>(CoreError::UnknownCommand)
        });
        assert!(matches!(own, Err(CoreError::UnknownCommand)));
        let swallowed = core.batch(|c| {
            cmd(c, "pause", json!({}))?;
            let inner = c.batch(|c| cmd(c, "Bad", json!({})));
            assert!(inner.is_err());
            cmd(c, "resume", json!({}))
        });
        assert!(matches!(swallowed, Err(CoreError::BatchAborted)));
        assert_eq!((&core.events, std::fs::read(&path)?), (&events, file));
        assert_eq!((core.next_seq()?, core.gate_open()), (2, true));
        cmd(&mut core, "stop", json!({}))?;
        assert_eq!(read_all(&path)?.events, core.events);
        Ok(())
    }

    #[test]
    fn inner_batch_that_appended_before_failing_leaves_nothing() -> R {
        let dir = tmp("batchinner")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        cmd(&mut core, "run", json!({}))?;
        let (events, file) = (core.events.clone(), std::fs::read(&path)?);
        let result = core.batch(|c| {
            cmd(c, "pause", json!({}))?;
            let inner = c.batch(|c| {
                cmd(c, "resume", json!({}))?;
                Err::<(), _>(CoreError::UnknownCommand)
            });
            assert!(matches!(inner, Err(CoreError::UnknownCommand)));
            cmd(c, "retry", json!({}))
        });
        assert!(matches!(result, Err(CoreError::BatchAborted)));
        assert_eq!((&core.events, std::fs::read(&path)?), (&events, file));
        cmd(&mut core, "stop", json!({}))?;
        let reopened = Core::open_quiet(&path)?;
        assert_eq!((reopened.events.len(), reopened.torn_tail()), (2, false));
        assert_eq!(reopened.events, core.events);
        Ok(())
    }

    #[test]
    fn failed_commit_sets_fault_and_leaves_memory_unchanged() -> R {
        let dir = tmp("batchfault")?;
        let path = dir.join("j.jsonl");
        let fail = Arc::new(AtomicBool::new(false));
        let (f, p) = (fail.clone(), path.clone());
        let mut core = Core::open_with_sink(&path, move |q| {
            Ok(Box::new(Flaky(Journal::open(q)?, f, p, Leave::Nothing)))
        })?;
        let result = core.batch(|c| {
            cmd(c, "pause", json!({}))?;
            fail.store(true, Ordering::SeqCst);
            Ok::<_, CoreError>(())
        });
        assert!(matches!(result, Err(CoreError::Write(_))));
        assert!(!core.gate_open() && core.events.is_empty() && read_all(&path)?.events.is_empty());
        assert_eq!(core.next_seq()?, 1);
        let refused: Result<(), CoreError> = core.batch(|_| Err(CoreError::UnknownCommand));
        assert!(matches!(refused, Err(CoreError::JournalFault(_))));
        Ok(())
    }

    #[test]
    fn empty_journal_gives_next_seq_one() -> R {
        let dir = tmp("empty")?;
        let core = Core::open_quiet(&dir.join("j.jsonl"))?;
        assert!(!core.torn_tail());
        assert_eq!(core.next_seq()?, 1);
        assert!(core.path().ends_with("j.jsonl"));
        Ok(())
    }

    #[test]
    fn torn_tail_is_skipped_flagged_and_gone_after_append() -> R {
        let dir = tmp("torn")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        core.append(ev(1)?)?;
        drop(core);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"{\"seq\":2,\"ki")?;
        let mut core = Core::open_quiet(&path)?;
        assert!(core.torn_tail());
        assert_eq!(core.next_seq()?, 2);
        core.append(ev(2)?)?;
        drop(core);
        let core = Core::open_quiet(&path)?;
        assert!(!core.torn_tail());
        assert_eq!(core.next_seq()?, 3);
        assert_eq!(read_all(&path)?.events.len(), 2);
        Ok(())
    }

    #[test]
    fn open_records_core_started_with_torn_flag() -> R {
        let dir = tmp("started")?;
        let path = dir.join("j.jsonl");
        let core = Core::open(&path)?;
        let e = core.events_after(0)[0].event();
        assert_eq!((e.seq, e.kind.as_str()), (1, "core_started"));
        let build = crate::failures::build_stamp(&std::env::current_exe()?);
        assert_eq!(e.data, Some(json!({"torn_tail": false, "build": build})));
        assert!(e.data.as_ref().is_some_and(|d| d["build"].is_string()));
        drop(core);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"{\"seq\":2,\"ki")?;
        let core = Core::open(&path)?;
        let e = core.events_after(1)[0].event();
        assert_eq!((e.seq, e.kind.as_str()), (2, "core_started"));
        assert_eq!(
            e.data,
            Some(json!({"torn_tail": true, "build": build, "previous_ended": false}))
        );
        Ok(())
    }

    #[test]
    fn start_after_start_without_stop_says_previous_did_not_end() -> R {
        let dir = tmp("unclean")?;
        let path = dir.join("j.jsonl");
        drop(Core::open(&path)?);
        let core = Core::open(&path)?;
        let data = core.events_after(1)[0].event().data.clone();
        let build = crate::failures::build_stamp(&std::env::current_exe()?);
        assert_eq!(
            data,
            Some(json!({"torn_tail": false, "build": build, "previous_ended": false}))
        );
        Ok(())
    }

    #[test]
    fn start_after_clean_stop_has_no_previous_ended() -> R {
        let dir = tmp("clean")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        core.record(crate::failures::core_stopped_cleanly())?;
        drop(core);
        let core = Core::open(&path)?;
        let data = core.events_after(2)[0].event().data.clone();
        let build = crate::failures::build_stamp(&std::env::current_exe()?);
        assert_eq!(data, Some(json!({"torn_tail": false, "build": build})));
        Ok(())
    }

    #[test]
    fn changed_middle_line_refuses_to_start() -> R {
        let dir = tmp("tamper")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        for seq in 1..=3 {
            core.append(ev(seq)?)?;
        }
        drop(core);
        let text = std::fs::read_to_string(&path)?;
        std::fs::write(&path, text.replacen("note", "nope", 1))?;
        assert!(matches!(
            Core::open_quiet(&path),
            Err(CoreError::Read(ReadError::Chain { .. }))
        ));
        Ok(())
    }

    #[test]
    fn empty_journal_has_no_units() -> R {
        let dir = tmp("nounits")?;
        let core = Core::open_quiet(&dir.join("j.jsonl"))?;
        assert!(core.units().is_empty());
        assert_eq!(
            core.handle_state(),
            Response::State {
                units: vec![],
                journal_fault: None
            }
        );
        Ok(())
    }

    #[test]
    fn two_projects_sharing_a_unit_id_are_listed_apart() -> R {
        let dir = tmp("shared")?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        let mut web = unit_ev(1, "status", "U-1", Some("running"))?;
        web.project = "web".to_string();
        core.append(web)?;
        core.append(unit_ev(2, "status", "U-1", Some("done"))?)?;
        let got: Vec<_> = core.units().into_iter().map(|u| (u.project, u.id, u.status)).collect();
        let want = [("kapel", Some(UnitStatus::Done)), ("web", Some(UnitStatus::Running))];
        let want: Vec<_> = want
            .into_iter()
            .map(|(p, s)| (p.to_string(), "U-1".to_string(), s))
            .collect();
        assert_eq!(got, want);
        Ok(())
    }

    #[test]
    fn units_follow_recorded_events_and_rolled_back_batches() -> R {
        let dir = tmp("unitscache")?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        core.append(unit_ev(1, "status", "U-1", Some("running"))?)?;
        assert_eq!(core.units()[0].status, Some(UnitStatus::Running));
        let (done, other) = (
            unit_ev(2, "status", "U-1", Some("done"))?,
            unit_ev(3, "status", "U-2", Some("running"))?,
        );
        let rolled = core.batch(|c| -> Result<(), CoreError> {
            c.append(done)?;
            c.append(other)?;
            Err(CoreError::UnknownCommand)
        });
        assert!(rolled.is_err());
        let after: Vec<_> = core.units().into_iter().map(|u| (u.id, u.status)).collect();
        assert_eq!(after, [("U-1".to_string(), Some(UnitStatus::Running))]);
        core.append(unit_ev(2, "status", "U-1", Some("done"))?)?;
        assert_eq!(core.units()[0].status, Some(UnitStatus::Done));
        Ok(())
    }

    fn kind_ev(seq: u64, project: &str, kind: &str) -> Result<Event, serde_json::Error> {
        serde_json::from_value(json!({"seq": seq, "kind": kind, "project": project, "who": {"role": "program"}}))
    }

    fn seqs(recs: Vec<&Recorded>) -> Vec<u64> {
        recs.iter().map(|r| r.event().seq).collect()
    }

    #[test]
    fn event_index_splits_projects_and_kinds_and_follows_appends() -> R {
        let dir = tmp("evindex")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        for (n, (project, kind)) in [("a", "note"), ("b", "note"), ("a", "move"), ("a", "note")]
            .iter()
            .enumerate()
        {
            core.append(kind_ev(n as u64 + 1, project, kind)?)?;
        }
        assert_eq!(seqs(core.events_of("a")), [1, 3, 4]);
        assert_eq!(seqs(core.events_of("b")), [2]);
        assert_eq!(seqs(core.events_of_kind("a", "note")), [1, 4]);
        assert_eq!(seqs(core.events_of_kind("a", "move")), [3]);
        assert!(core.events_of("zz").is_empty() && core.events_of_kind("a", "zz").is_empty());
        core.append(kind_ev(5, "b", "move")?)?;
        assert_eq!(seqs(core.events_of("b")), [2, 5]);
        assert_eq!(seqs(core.events_of_kind("b", "move")), [5]);
        let reopened = Core::open_quiet(&path)?;
        assert_eq!(seqs(reopened.events_of("a")), [1, 3, 4]);
        Ok(())
    }

    #[test]
    fn event_index_drops_rolled_back_batches() -> R {
        let dir = tmp("evindexrb")?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        core.append(kind_ev(1, "a", "note")?)?;
        let (staged, later) = (kind_ev(2, "a", "note")?, kind_ev(2, "a", "move")?);
        let failed = core.batch(|c| -> Result<(), CoreError> {
            c.append(staged)?;
            assert_eq!(seqs(c.events_of("a")), [1, 2]);
            Err(CoreError::UnknownCommand)
        });
        assert!(failed.is_err());
        core.append(later)?;
        assert_eq!(seqs(core.events_of_kind("a", "note")), [1]);
        assert_eq!(seqs(core.events_of_kind("a", "move")), [2]);
        assert_eq!(seqs(core.events_of("a")), [1, 2]);
        Ok(())
    }

    fn units_from_scratch(core: &Core) -> Vec<(String, String)> {
        let keys: BTreeSet<_> = core
            .events
            .iter()
            .filter_map(|r| r.event().unit.clone().map(|u| (r.event().project.clone(), u)))
            .collect();
        keys.into_iter().collect()
    }

    fn unit_keys(core: &Core) -> Vec<(String, String)> {
        core.units().into_iter().map(|u| (u.project, u.id)).collect()
    }

    #[test]
    fn unit_list_drops_rolled_back_units_and_matches_a_rebuild() -> R {
        let dir = tmp("keycache")?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        let first = unit_ev(1, "status", "U-1", Some("running"))?;
        let failed = core.batch(|c| -> Result<(), CoreError> {
            c.append(first)?;
            assert_eq!(unit_keys(c).len(), 1);
            Err(CoreError::UnknownCommand)
        });
        assert!(failed.is_err());
        let second = unit_ev(1, "status", "U-2", Some("running"))?;
        core.batch(|c| c.append(second).map(|_| ()))?;
        assert_eq!(unit_keys(&core), [("kapel".to_string(), "U-2".to_string())]);
        for n in 3..8_u64 {
            let ev = unit_ev(n, "status", &format!("U-{n}"), Some("running"))?;
            let res = core.batch(|c| -> Result<(), CoreError> {
                c.append(ev)?;
                assert!(!unit_keys(c).is_empty());
                if n % 2 == 0 {
                    Err(CoreError::UnknownCommand)
                } else {
                    Ok(())
                }
            });
            assert_eq!(res.is_ok(), n % 2 == 1);
            if n % 2 == 1 {
                assert_eq!(unit_keys(&core), units_from_scratch(&core));
            }
        }
        Ok(())
    }

    #[test]
    fn units_follow_the_journal_across_cores_and_failed_batches() -> R {
        let dir = tmp("epoch")?;
        let (path_a, path_b) = (dir.join("a.jsonl"), dir.join("b.jsonl"));
        let e0 = kapel_journal::epoch::epoch();
        let mut a = Core::open_quiet(&path_a)?;
        assert!(kapel_journal::epoch::epoch() > e0);
        a.append(unit_ev(1, "status", "U-1", Some("running"))?)?;
        assert_eq!(a.units()[0].status, Some(UnitStatus::Running));
        let done = unit_ev(2, "status", "U-1", Some("done"))?;
        let e1 = kapel_journal::epoch::epoch();
        let failed = a.batch(|c| -> Result<(), CoreError> {
            c.append(done)?;
            assert_eq!(c.units()[0].status, Some(UnitStatus::Done));
            Err(CoreError::UnknownCommand)
        });
        assert!(failed.is_err());
        assert!(kapel_journal::epoch::epoch() > e1);
        assert_eq!(a.units()[0].status, Some(UnitStatus::Running));
        let mut b = Core::open_quiet(&path_b)?;
        b.append(unit_ev(1, "status", "U-9", Some("done"))?)?;
        assert_eq!(b.units()[0].id, "U-9");
        assert_eq!(a.units()[0].id, "U-1");
        let e2 = kapel_journal::epoch::epoch();
        drop(a);
        assert!(kapel_journal::epoch::epoch() > e2);
        drop(b);
        let mut again = Core::open_quiet(&path_b)?;
        again.append(unit_ev(2, "status", "U-9", Some("running"))?)?;
        assert_eq!(again.units()[0].status, Some(UnitStatus::Running));
        Ok(())
    }

    #[test]
    fn units_survive_reopen_and_agree_with_state() -> R {
        let dir = tmp("reopen")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        core.append(unit_ev(1, "status", "U-2", Some("running"))?)?;
        core.append(unit_ev(2, "status", "U-1", Some("running"))?)?;
        core.append(unit_ev(3, "status", "U-2", Some("done"))?)?;
        core.append(unit_ev(4, "note", "U-3", None)?)?;
        assert_eq!(core.next_seq()?, 5);
        assert_eq!(core.events, read_all(&path)?.events);
        let before = core.units();
        drop(core);
        let core = Core::open_quiet(&path)?;
        assert_eq!(core.units(), before);
        assert_eq!(core.next_seq()?, 5);
        let ids: Vec<&str> = before.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids, ["U-1", "U-2", "U-3"]);
        let state = State::from_file(&path)?;
        for u in &before {
            assert_eq!(state.status_in(&u.project, &u.id), u.status);
            assert_eq!(state.last_move_ms_in(&u.project, &u.id), Some(u.last_move_ms));
        }
        assert_eq!(before[1].status, Some(UnitStatus::Done));
        assert_eq!(before[2].status, None);
        assert_eq!(
            core.handle_state(),
            Response::State {
                units: before,
                journal_fault: None
            }
        );
        Ok(())
    }

    #[test]
    fn last_seq_at_maximum_is_refused() -> R {
        let dir = tmp("maxseq")?;
        let path = dir.join("j.jsonl");
        Core::open_quiet(&path)?.append(ev(u64::MAX)?)?;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"{\"seq\":")?;
        let before = std::fs::read(&path)?;
        assert!(matches!(Core::open_quiet(&path), Err(CoreError::SeqExhausted)));
        assert_eq!(std::fs::read(&path)?, before);
        Ok(())
    }

    #[test]
    fn folded_events_skip_bulk_kinds_and_agree_after_reopen() -> R {
        let dir = tmp("folded")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        for (seq, kind) in [
            (1, "status"),
            (2, "tool_call"),
            (3, "note"),
            (4, "code_check"),
            (5, "status"),
        ] {
            core.append(unit_ev(seq, kind, "U-1", None)?)?;
        }
        let kinds = |evs: &[Recorded]| evs.iter().map(|r| r.event().kind.clone()).collect::<Vec<_>>();
        assert_eq!(kinds(core.folded_events()), ["status", "note", "status"]);
        assert_eq!(kinds(core.events_after(0)).len(), 5);
        assert!(core.events_after(0).iter().any(|r| r.event().kind == "tool_call"));
        let reopened = Core::open_quiet(&path)?;
        assert_eq!(reopened.folded_events(), core.folded_events());
        assert_eq!(reopened.folded_events(), without_bulk(&reopened.events));
        Ok(())
    }

    #[test]
    fn failed_batch_keeps_folded_events_in_step_with_events() -> R {
        let dir = tmp("foldedfail")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open_quiet(&path)?;
        core.append(unit_ev(1, "status", "U-1", None)?)?;
        core.append(unit_ev(2, "hook_callback", "U-1", None)?)?;
        let result = core.batch(|c| {
            c.append(unit_ev(3, "note", "U-1", None)?)?;
            c.append(unit_ev(4, "test_outcome", "U-1", None)?)?;
            assert_eq!(c.folded_events().len(), 2);
            Err::<(), Box<dyn std::error::Error>>("stop".into())
        });
        assert!(result.is_err());
        assert_eq!(core.events.len(), 2);
        assert_eq!(core.folded_events(), without_bulk(&core.events));
        assert_eq!(core.folded_events().len(), 1);
        Ok(())
    }
}
