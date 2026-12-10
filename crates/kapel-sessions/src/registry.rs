//! Session registry folded from journal events: creation and listing, state survives a restart (R-003, R-004).

use crate::record::SessionRecord;
use crate::state::{SessionState, TransitionError, Trigger, next};
use crate::stream::NewEvent;
use kapel_journal::{Recorded, Who};
use kapel_model::{EnvValue, Role};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A session as the registry knows it.
/// `state` is None until the session's session_init event; later events move it with next().
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub record: SessionRecord,
    /// Project of the session_created event.
    pub project: String,
    pub state: Option<SessionState>,
    /// Every state the session entered, in journal order (no entry for a rejected transition).
    pub history: Vec<SessionState>,
    /// The harness's own session ids from the session_init events: journal order, no duplicates.
    pub harness_ids: Vec<String>,
}

/// A state event that was not a valid transition; the session's state stayed unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anomaly {
    pub session: String,
    pub kind: String,
}

/// All sessions of the journal, keyed by session number.
#[derive(Debug, Default, Clone)]
pub struct Registry {
    entries: BTreeMap<String, Entry>,
    anomalies: Vec<Anomaly>,
    /// Open permission requests per session.
    open: BTreeMap<String, usize>,
    /// Target of the owner word just before the next event.
    worded: Option<String>,
}

/// The folded registry with the events it covers: their number and clones of sampled events of them.
struct Cached {
    registry: Arc<Registry>,
    len: usize,
    addr: usize,
    epoch: u64,
    samples: Vec<(usize, Recorded)>,
}

/// Positions checked in a fold of `len` events: all up to 4096, else the first 64, the last 64
/// and every 997th.
fn sampled(events: &[Recorded]) -> Vec<(usize, Recorded)> {
    let len = events.len();
    let positions: Vec<usize> = if len <= 4096 {
        (0..len).collect()
    } else {
        (0..64).chain(len - 64..len).chain((0..len).step_by(997)).collect()
    };
    positions.into_iter().map(|at| (at, events[at].clone())).collect()
}

fn same_prefix(cached: &Cached, events: &[Recorded]) -> bool {
    cached.addr == events.as_ptr() as usize
        && cached.epoch == kapel_journal::epoch::epoch()
        && cached.samples.iter().all(|(at, rec)| events.get(*at) == Some(rec))
}

static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

impl Registry {
    /// Same as `from_events`, but the fold of the last call is kept process-wide: a slice that
    /// goes on from the kept one (every sampled event of the kept fold equals the event of the
    /// slice at its position, at the same buffer address and in the same journal epoch) folds only the new events; any other slice is folded whole and replaces the kept fold.
    pub fn shared(events: &[Recorded]) -> Arc<Registry> {
        if events.is_empty() {
            return Arc::new(Self::default());
        }
        let epoch = kapel_journal::epoch::epoch();
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let registry = match cache.as_ref() {
            Some(c) if c.len == events.len() && same_prefix(c, events) => return c.registry.clone(),
            Some(c) if c.len < events.len() && same_prefix(c, events) => {
                let mut registry = (*c.registry).clone();
                for recorded in &events[c.len..] {
                    registry.apply(recorded);
                }
                Arc::new(registry)
            }
            _ => Arc::new(Self::from_events(events)),
        };
        *cache = Some(Cached {
            registry: registry.clone(),
            len: events.len(),
            addr: events.as_ptr() as usize,
            epoch,
            samples: sampled(events),
        });
        registry
    }

    /// Fold the journal in order. `session_created` (valid record only, first one wins) creates an entry;
    /// state events move an existing session with next(), and an invalid move becomes an anomaly.
    pub fn from_events(events: &[Recorded]) -> Self {
        let mut registry = Self::default();
        for recorded in events {
            registry.apply(recorded);
        }
        registry
    }

    /// Fold one more journal event into the registry; the events must come in journal order.
    pub fn apply(&mut self, recorded: &Recorded) {
        let event = recorded.event();
        let after_word = self.worded.take();
        if event.kind == "owner_word" {
            self.worded = event
                .data
                .as_ref()
                .and_then(|d| d["subject"]["target"].as_str())
                .map(str::to_string);
        }
        if event.kind == "session_created" {
            let Some(data) = event.data.clone() else {
                return;
            };
            let Ok(record) = serde_json::from_value::<SessionRecord>(data) else {
                return;
            };
            let number = record.number.clone();
            self.entries.entry(number).or_insert(Entry {
                record,
                project: event.project.clone(),
                state: None,
                history: Vec::new(),
                harness_ids: Vec::new(),
            });
            return;
        }
        let Some(number) = event.who.session.as_deref() else {
            return;
        };
        let Some(entry) = self.entries.get_mut(number) else {
            return;
        };
        if event.kind == "session_init" {
            keep_harness_id(&mut entry.harness_ids, event.data.as_ref());
        }
        if event.kind == "permission_answered" && after_word.is_some_and(|t| t == format!("session/{number}")) {
            return;
        }
        let waiting = entry.state == Some(SessionState::WaitingPermission);
        let count = self.open.entry(number.to_string()).or_insert(0);
        if waiting && event.kind == "permission_request" {
            *count += 1;
            return;
        }
        if waiting && event.kind == "permission_answered" && *count > 1 {
            *count -= 1;
            return;
        }
        let Some(result) = apply(&event.kind, event.data.as_ref(), entry.state) else {
            return;
        };
        match result {
            Ok(state) => {
                *count = usize::from(state == SessionState::WaitingPermission);
                entry.state = Some(state);
                entry.history.push(state);
            }
            Err(_) => self.anomalies.push(Anomaly {
                session: number.into(),
                kind: event.kind.clone(),
            }),
        }
    }

    /// The session with this exact number.
    pub fn get(&self, number: &str) -> Option<&Entry> {
        self.entries.get(number)
    }

    /// The session that had this harness session id; the first by list order.
    pub fn by_harness_id(&self, id: &str) -> Option<&Entry> {
        self.list()
            .into_iter()
            .find(|e| e.harness_ids.iter().any(|known| known == id))
    }

    /// All sessions sorted by number: numerically when the number is decimal, then by text.
    pub fn list(&self) -> Vec<&Entry> {
        let mut entries: Vec<&Entry> = self.entries.values().collect();
        entries.sort_by_key(|e| (e.record.number.parse::<u64>().ok(), e.record.number.clone()));
        entries
    }

    /// The sessions of one project in one role, in list order.
    pub fn by_project_role(&self, project: &str, role: Role) -> Vec<&Entry> {
        self.list()
            .into_iter()
            .filter(|e| e.project == project && e.record.role == role)
            .collect()
    }

    /// The number of the session that started this one, if it has a starter.
    pub fn started_by(&self, number: &str) -> Option<&str> {
        self.get(number)?.record.started_by.as_deref()
    }

    /// The sessions started by `parent`, in list order.
    pub fn children_of(&self, parent: &str) -> Vec<&Entry> {
        self.list()
            .into_iter()
            .filter(|e| e.record.started_by.as_deref() == Some(parent))
            .collect()
    }

    /// The Center session that nobody started; the first by list order.
    pub fn center_session(&self) -> Option<&Entry> {
        self.list()
            .into_iter()
            .find(|e| e.record.role == Role::Center && e.record.started_by.is_none())
    }

    /// The sessions a center started: its sub-centers.
    pub fn subcenters_of(&self, center_number: &str) -> Vec<&Entry> {
        self.children_of(center_number)
    }

    /// How many sessions have this role, across all projects.
    pub fn count_by_role(&self, role: Role) -> usize {
        self.entries.values().filter(|e| e.record.role == role).count()
    }

    /// The next free session number: the highest numeric number plus one, or "1" when there is none.
    pub fn next_number(&self) -> String {
        let highest = self
            .entries
            .keys()
            .filter_map(|n| n.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        highest.saturating_add(1).to_string()
    }

    /// Rejected state transitions, in journal order.
    pub fn anomalies(&self) -> &[Anomaly] {
        &self.anomalies
    }
}

/// Add the harness session id of a session_init event's data, if it has a new non-empty one.
fn keep_harness_id(ids: &mut Vec<String>, data: Option<&Value>) {
    let id = data.and_then(|d| d.get("harness_session")).and_then(Value::as_str);
    if let Some(id) = id.filter(|id| !id.is_empty() && !ids.iter().any(|known| known == id)) {
        ids.push(id.into());
    }
}

/// The transition an event kind asks for, or None when the kind does not move session state.
fn apply(
    kind: &str,
    data: Option<&Value>,
    state: Option<SessionState>,
) -> Option<Result<SessionState, TransitionError>> {
    let is_error = data
        .and_then(|d| d.get("is_error"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(match kind {
        "session_init" => next(state, Trigger::Started),
        "session_result" => next(state, Trigger::TurnResult { is_error }),
        "permission_request" => next(state, Trigger::PermissionRequested),
        "permission_answered" => next(state, Trigger::PermissionAnswered),
        "session_dropped" => next(state, Trigger::Dropped),
        "session_start_rejected" => match state {
            None => next(None, Trigger::Started).and_then(|working| next(Some(working), Trigger::Failed)),
            Some(_) => next(state, Trigger::Failed),
        },
        _ => return None,
    })
}

/// The journal event that records a new session; its data is the whole record.
pub fn created_event(rec: &SessionRecord, project: &str) -> NewEvent {
    NewEvent {
        kind: "session_created".into(),
        project: project.into(),
        who: Who {
            role: rec.role,
            session: Some(rec.number.clone()),
            env: Some(EnvValue::Value(crate::HARNESS.into())),
            model: Some(EnvValue::Value(rec.model.clone())),
        },
        device: rec.device.clone(),
        package_version: Some(rec.system.package_version.clone()),
        data: serde_json::to_value(rec).unwrap_or(Value::Null),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{Effort, Permissions, RoleVariant, SystemRef};
    use kapel_model::Role;
    use serde_json::json;

    fn rec(number: &str, device: &str, role: Role, variant: RoleVariant) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: device.into(),
            folder: "f".into(),
            role,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant,
            resumes: None,
            started_by: None,
            connection: None,
        }
    }

    /// A temp folder that is emptied on creation and deleted on drop.
    struct TmpDir(std::path::PathBuf);

    impl TmpDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("kapel-registry-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl std::ops::Deref for TmpDir {
        type Target = std::path::Path;

        fn deref(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TmpDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn journal_events(name: &str, items: Vec<NewEvent>) -> Vec<Recorded> {
        let dir = TmpDir::new(name);
        let mut journal = kapel_journal::Journal::open(&dir.join("journal.jsonl")).unwrap();
        items
            .into_iter()
            .zip(1u64..)
            .map(|(item, seq)| journal.append(item.into_event(seq)).unwrap())
            .collect()
    }

    fn ev(r: &SessionRecord, kind: &str, data: Value) -> NewEvent {
        let mut e = created_event(r, "p");
        e.kind = kind.into();
        e.data = data;
        e
    }

    #[test]
    fn shared_equals_from_events_when_the_journal_changes() {
        let made = |name: &str, numbers: &[&str]| {
            let items = numbers
                .iter()
                .map(|n| created_event(&rec(n, "dev-a", Role::Executor, RoleVariant::Executor), "p"))
                .collect();
            journal_events(name, items)
        };
        let check = |events: &[Recorded]| {
            assert_eq!(
                format!("{:?}", Registry::shared(events)),
                format!("{:?}", Registry::from_events(events))
            );
        };
        let base = made("shared-base", &["1", "2", "3", "4", "5", "6"]);
        check(&base[..3]);
        check(&base[..4]);
        check(&base);
        check(&base[..2]);
        check(&made("shared-other", &["7", "8"]));
        let same_len = made("shared-same-len", &["9", "10"]);
        check(&same_len);
        let with_tail = |name: &str, numbers: &[&str]| -> Vec<Recorded> {
            std::iter::once(same_len[0].clone())
                .chain(made(name, numbers)[1..].iter().cloned())
                .collect()
        };
        check(&with_tail("shared-rolled", &["9", "11", "12"]));
        check(&with_tail("shared-rewritten", &["9", "13", "14", "15"]));
        check(&[]);
    }

    #[test]
    fn shared_keeps_two_live_journals_apart_and_folds_again_after_a_bump() {
        let made = |name: &str, middle: &str| {
            let items = ["1", middle, "3"]
                .iter()
                .map(|n| created_event(&rec(n, "dev-a", Role::Executor, RoleVariant::Executor), "p"))
                .collect();
            journal_events(name, items)
        };
        let one = made("live-one", "2");
        let two = made("live-two", "4");
        for events in [&one, &two, &one, &two] {
            assert_eq!(
                format!("{:?}", Registry::shared(events)),
                format!("{:?}", Registry::from_events(events))
            );
        }
        let before = Registry::shared(&one);
        kapel_journal::epoch::bump();
        let after = Registry::shared(&one);
        assert!(!Arc::ptr_eq(&before, &after));
        assert_eq!(format!("{after:?}"), format!("{:?}", Registry::from_events(&one)));
    }

    #[test]
    fn shared_rejects_a_journal_with_a_different_middle() {
        let made = |name: &str, numbers: &[&str]| {
            let items = numbers
                .iter()
                .map(|n| created_event(&rec(n, "dev-a", Role::Executor, RoleVariant::Executor), "p"))
                .collect();
            journal_events(name, items)
        };
        let check = |events: &[Recorded]| {
            assert_eq!(
                format!("{:?}", Registry::shared(events)),
                format!("{:?}", Registry::from_events(events))
            );
        };
        let one = made("middle-one", &["1", "2", "3"]);
        let with_middle = |name: &str, numbers: &[&str]| -> Vec<Recorded> {
            let other = made(name, numbers);
            let mut events = vec![one[0].clone(), other[1].clone()];
            events.extend(one[2..].iter().cloned());
            events
        };
        check(&one);
        let two = with_middle("middle-two", &["1", "4", "3"]);
        check(&two);
        check(&one);
        let mut longer = with_middle("middle-longer", &["1", "5", "3"]);
        longer.extend(made("middle-tail", &["6"]));
        check(&longer);
    }

    #[test]
    fn three_sessions_two_devices_keep_role_device_and_version() {
        let a = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let b = rec("2", "dev-b", Role::Executor, RoleVariant::Executor);
        let c = rec("3", "dev-a", Role::Reviewer, RoleVariant::Reviewer);
        let events = journal_events(
            "three",
            vec![created_event(&a, "p"), created_event(&b, "p"), created_event(&c, "p")],
        );
        let reg = Registry::from_events(&events);
        assert_eq!(reg.list().len(), 3);
        assert_eq!(
            reg.get("1").map(|e| (e.record.device.as_str(), e.record.role)),
            Some(("dev-a", Role::Executor))
        );
        assert_eq!(reg.get("2").map(|e| e.record.device.as_str()), Some("dev-b"));
        assert_eq!(
            reg.get("3").map(|e| (e.record.device.as_str(), e.record.role)),
            Some(("dev-a", Role::Reviewer))
        );
        assert!(reg.list().iter().all(|e| e.record.system.package_version == "1.2"));
        let numbers: Vec<&str> = reg.list().iter().map(|e| e.record.number.as_str()).collect();
        assert_eq!(numbers, ["1", "2", "3"]);
        assert!(reg.get("9").is_none());
        assert_eq!(reg.get("1").map(|e| &e.record), Some(&a));
        let ten = rec("10", "dev-b", Role::Executor, RoleVariant::Executor);
        let order = journal_events("order", vec![created_event(&ten, "p"), created_event(&b, "p")]);
        let reg = Registry::from_events(&order);
        let numbers: Vec<&str> = reg.list().iter().map(|e| e.record.number.as_str()).collect();
        assert_eq!(numbers, ["2", "10"]);
    }

    #[test]
    fn unknown_kind_is_ignored() {
        let a = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let b = rec("2", "dev-b", Role::Executor, RoleVariant::Executor);
        let mut note = created_event(&b, "p");
        note.kind = "session_note".into();
        let events = journal_events("unknown", vec![created_event(&a, "p"), note]);
        let reg = Registry::from_events(&events);
        assert_eq!(reg.list().len(), 1);
        assert!(reg.get("1").is_some());
        assert!(reg.get("2").is_none());
    }

    #[test]
    fn session_moves_through_states_by_events() {
        let r = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let items = [
            created_event(&r, "p"),
            ev(&r, "session_init", json!({})),
            ev(&r, "permission_request", json!({})),
            ev(&r, "permission_answered", json!({})),
            ev(&r, "session_result", json!({"is_error": false})),
        ];
        let expected = [
            None,
            Some(SessionState::Working),
            Some(SessionState::WaitingPermission),
            Some(SessionState::Working),
            Some(SessionState::Finished),
        ];
        for n in 1..=5 {
            let reg = Registry::from_events(&journal_events(&format!("flow{n}"), items[..n].to_vec()));
            assert_eq!(reg.get("1").and_then(|e| e.state), expected[n - 1]);
            assert!(reg.anomalies().is_empty());
        }
        let others = [
            (
                "2",
                vec![
                    ("session_init", json!({})),
                    ("session_result", json!({"is_error": true})),
                ],
                SessionState::Error,
            ),
            (
                "3",
                vec![("session_init", json!({})), ("session_dropped", json!({}))],
                SessionState::Dropped,
            ),
            (
                "4",
                vec![("session_start_rejected", json!({"reason": "missing_capabilities"}))],
                SessionState::Error,
            ),
            (
                "5",
                vec![
                    ("session_init", json!({})),
                    ("session_start_rejected", json!({"reason": "missing_capabilities"})),
                ],
                SessionState::Error,
            ),
        ];
        for (number, steps, want) in others {
            let r = rec(number, "dev-a", Role::Executor, RoleVariant::Executor);
            let mut events = vec![created_event(&r, "p")];
            events.extend(steps.into_iter().map(|(kind, data)| ev(&r, kind, data)));
            let reg = Registry::from_events(&journal_events(&format!("other{number}"), events));
            assert_eq!(reg.get(number).and_then(|e| e.state), Some(want));
            assert!(reg.anomalies().is_empty());
        }
    }

    #[test]
    fn owner_answer_is_counted_once() {
        let r = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let word = json!({"subject": {"target": "session/1"}});
        let items = [
            created_event(&r, "p"),
            ev(&r, "session_init", json!({})),
            ev(&r, "permission_request", json!({})),
            ev(&r, "permission_request", json!({})),
            ev(&r, "owner_word", word),
            ev(&r, "permission_answered", json!({})),
            ev(&r, "permission_answered", json!({})),
            ev(&r, "permission_answered", json!({})),
        ];
        for (n, want) in [(7, SessionState::WaitingPermission), (8, SessionState::Working)] {
            let reg = Registry::from_events(&journal_events(&format!("word{n}"), items[..n].to_vec()));
            assert_eq!(reg.get("1").and_then(|e| e.state), Some(want));
            assert!(reg.anomalies().is_empty());
        }
    }

    #[test]
    fn folding_in_two_parts_equals_folding_the_whole() {
        let r = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let word = json!({"subject": {"target": "session/1"}});
        let items = [
            created_event(&r, "p"),
            ev(&r, "session_init", json!({})),
            ev(&r, "permission_request", json!({})),
            ev(&r, "permission_request", json!({})),
            ev(&r, "owner_word", word),
            ev(&r, "permission_answered", json!({})),
            ev(&r, "permission_answered", json!({})),
            ev(&r, "permission_answered", json!({})),
            ev(&r, "session_init", json!({})),
        ];
        let events = journal_events("split", items.to_vec());
        let whole = Registry::from_events(&events);
        for split in [3, 4, 5] {
            let mut part = Registry::from_events(&events[..split]);
            for recorded in &events[split..] {
                part.apply(recorded);
            }
            assert_eq!(part.list(), whole.list());
            assert_eq!(part.anomalies(), whole.anomalies());
        }
        assert_eq!(whole.get("1").map(|e| e.history.len()), Some(3));
        assert_eq!(whole.anomalies().len(), 1);
    }

    #[test]
    fn session_waits_until_no_request_is_open() {
        let r = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let items = [
            created_event(&r, "p"),
            ev(&r, "session_init", json!({})),
            ev(&r, "permission_request", json!({})),
            ev(&r, "permission_request", json!({})),
            ev(&r, "permission_answered", json!({})),
            ev(&r, "permission_answered", json!({})),
        ];
        let expected = [
            SessionState::Working,
            SessionState::WaitingPermission,
            SessionState::WaitingPermission,
            SessionState::WaitingPermission,
            SessionState::Working,
        ];
        for (n, want) in expected.into_iter().enumerate() {
            let reg = Registry::from_events(&journal_events(&format!("open{n}"), items[..n + 2].to_vec()));
            assert_eq!(reg.get("1").and_then(|e| e.state), Some(want));
            assert!(reg.anomalies().is_empty());
        }
    }

    #[test]
    fn invalid_transition_lands_in_anomalies_and_keeps_state() {
        let r = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let unknown = rec("9", "dev-a", Role::Executor, RoleVariant::Executor);
        let events = journal_events(
            "invalid",
            vec![
                created_event(&r, "p"),
                ev(&r, "permission_answered", json!({})),
                ev(&r, "session_init", json!({})),
                ev(&r, "session_result", json!({"is_error": false})),
                ev(&r, "permission_request", json!({})),
                ev(&unknown, "session_init", json!({})),
            ],
        );
        let reg = Registry::from_events(&events);
        assert_eq!(reg.get("1").and_then(|e| e.state), Some(SessionState::Finished));
        assert_eq!(
            reg.anomalies(),
            [
                Anomaly {
                    session: "1".into(),
                    kind: "permission_answered".into()
                },
                Anomaly {
                    session: "1".into(),
                    kind: "permission_request".into()
                },
            ]
        );
        assert!(reg.get("9").is_none());
    }

    #[test]
    fn queries_by_project_role_and_count_by_role() {
        let a = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let b = rec("2", "dev-b", Role::Executor, RoleVariant::Executor);
        let c = rec("3", "dev-a", Role::Reviewer, RoleVariant::Reviewer);
        let events = journal_events(
            "queries",
            vec![created_event(&a, "p"), created_event(&b, "q"), created_event(&c, "p")],
        );
        let reg = Registry::from_events(&events);
        let pe = reg.by_project_role("p", Role::Executor);
        assert_eq!(pe.iter().map(|e| e.record.number.as_str()).collect::<Vec<_>>(), ["1"]);
        let qe = reg.by_project_role("q", Role::Executor);
        assert_eq!(qe.iter().map(|e| e.record.number.as_str()).collect::<Vec<_>>(), ["2"]);
        let pr = reg.by_project_role("p", Role::Reviewer);
        assert_eq!(pr.iter().map(|e| e.record.number.as_str()).collect::<Vec<_>>(), ["3"]);
        assert!(reg.by_project_role("q", Role::Reviewer).is_empty());
        assert!(reg.by_project_role("zz", Role::Executor).is_empty());
        assert_eq!(reg.count_by_role(Role::Executor), 2);
        assert_eq!(reg.count_by_role(Role::Reviewer), 1);
        assert_eq!(reg.count_by_role(Role::Center), 0);
        assert_eq!(reg.get("2").map(|e| e.project.as_str()), Some("q"));
    }

    #[test]
    fn next_number_is_highest_plus_one_and_skips_non_numeric() {
        assert_eq!(Registry::from_events(&[]).next_number(), "1");
        let used = [1, 2, 5].map(|n| rec(&n.to_string(), "dev-a", Role::Executor, RoleVariant::Executor));
        let events = journal_events("next2", used.iter().map(|r| created_event(r, "p")).collect());
        assert_eq!(Registry::from_events(&events).next_number(), "6");
        let mixed = ["9", "10", "x"].map(|n| rec(n, "dev-a", Role::Executor, RoleVariant::Executor));
        let events = journal_events("next3", mixed.iter().map(|r| created_event(r, "p")).collect());
        assert_eq!(Registry::from_events(&events).next_number(), "11");
    }

    #[test]
    fn history_follows_events_and_closed_session_stays_listed() {
        let r = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let events = journal_events(
            "hist",
            vec![
                created_event(&r, "p"),
                ev(&r, "session_init", json!({})),
                ev(&r, "permission_request", json!({})),
                ev(&r, "permission_answered", json!({})),
                ev(&r, "session_result", json!({"is_error": false})),
            ],
        );
        let reg = Registry::from_events(&events);
        let closed = reg.get("1");
        assert_eq!(
            closed.map(|e| e.history.clone()),
            Some(vec![
                SessionState::Working,
                SessionState::WaitingPermission,
                SessionState::Working,
                SessionState::Finished,
            ])
        );
        assert_eq!(closed.and_then(|e| e.state), Some(SessionState::Finished));
        assert_eq!(reg.list().len(), 1);
        assert!(reg.anomalies().is_empty());
        assert_eq!(
            closed.map(|e| SessionRecord::resume(&e.record, "2".into()).resumes),
            Some(Some("1".to_string()))
        );
    }

    #[test]
    fn history_skips_rejected_transition_and_records_start_rejection_and_drop() {
        let r1 = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let r2 = rec("2", "dev-a", Role::Executor, RoleVariant::Executor);
        let r3 = rec("3", "dev-a", Role::Executor, RoleVariant::Executor);
        let events = journal_events(
            "hist2",
            vec![
                created_event(&r1, "p"),
                created_event(&r2, "p"),
                created_event(&r3, "p"),
                ev(&r1, "session_init", json!({})),
                ev(&r1, "permission_answered", json!({})),
                ev(&r1, "session_note", json!({})),
                ev(&r2, "session_start_rejected", json!({"reason": "missing_capabilities"})),
                ev(&r3, "session_init", json!({})),
                ev(&r3, "session_dropped", json!({})),
            ],
        );
        let reg = Registry::from_events(&events);
        assert_eq!(
            reg.get("1").map(|e| e.history.clone()),
            Some(vec![SessionState::Working])
        );
        assert_eq!(reg.get("1").and_then(|e| e.state), Some(SessionState::Working));
        assert_eq!(reg.anomalies().len(), 1);
        assert_eq!(reg.anomalies()[0].kind, "permission_answered");
        assert_eq!(reg.get("2").map(|e| e.history.clone()), Some(vec![SessionState::Error]));
        assert_eq!(
            reg.get("3").map(|e| e.history.clone()),
            Some(vec![SessionState::Working, SessionState::Dropped])
        );
    }

    #[test]
    fn subcenters_are_the_direct_children_of_the_center() {
        let center = rec("1", "d", Role::Center, RoleVariant::Orchestrator);
        let mut sub_a = rec("2", "d", Role::Center, RoleVariant::Orchestrator);
        let mut sub_b = rec("3", "d", Role::Center, RoleVariant::Orchestrator);
        let mut grand = rec("4", "d", Role::Executor, RoleVariant::Executor);
        sub_a.started_by = Some("1".into());
        sub_b.started_by = Some("1".into());
        grand.started_by = Some("2".into());
        let loner = rec("5", "d", Role::Executor, RoleVariant::Executor);
        let events = journal_events(
            "subcenters",
            [&loner, &grand, &sub_b, &sub_a, &center]
                .into_iter()
                .map(|r| created_event(r, "p"))
                .collect(),
        );
        let reg = Registry::from_events(&events);
        let numbers = |v: Vec<&Entry>| v.iter().map(|e| e.record.number.clone()).collect::<Vec<_>>();
        assert_eq!(numbers(reg.subcenters_of("1")), ["2", "3"]);
        assert_eq!(numbers(reg.children_of("2")), ["4"]);
        assert!(reg.subcenters_of("99").is_empty());
        assert_eq!(reg.started_by("4"), Some("2"));
        assert_eq!(reg.started_by("1"), None);
        assert_eq!(reg.center_session().map(|e| e.record.number.as_str()), Some("1"));
    }

    #[test]
    fn sessions_are_found_by_every_harness_id_they_had() {
        let a = rec("1", "d", Role::Executor, RoleVariant::Executor);
        let b = rec("2", "d", Role::Executor, RoleVariant::Executor);
        let init = |r: &SessionRecord, id: &str| ev(r, "session_init", json!({"harness_session": id}));
        let events = journal_events(
            "harness",
            vec![
                created_event(&a, "p"),
                created_event(&b, "p"),
                init(&a, "h-2"),
                init(&b, "h-3"),
                init(&a, "h-1"),
                init(&a, "h-2"),
                ev(&b, "session_note", json!({"harness_session": "h-9"})),
            ],
        );
        let reg = Registry::from_events(&events);
        assert_eq!(reg.get("1").map(|e| e.harness_ids.join(",")), Some("h-2,h-1".into()));
        assert_eq!(reg.get("2").map(|e| e.harness_ids.join(",")), Some("h-3".into()));
        // The second and third init of session 1 are rejected moves; their ids still count.
        assert_eq!(reg.anomalies().len(), 2);
        let found = |id: &str| reg.by_harness_id(id).map(|e| e.record.number.as_str());
        assert_eq!(found("h-2"), Some("1"));
        assert_eq!(found("h-1"), Some("1"));
        assert_eq!(found("h-3"), Some("2"));
        assert_eq!(found("h-9"), None);
        assert_eq!(found("1"), None);
    }

    #[test]
    fn an_init_event_without_a_harness_id_adds_none() {
        let r = rec("1", "d", Role::Executor, RoleVariant::Executor);
        let events = journal_events(
            "oldinit",
            vec![created_event(&r, "p"), ev(&r, "session_init", json!({}))],
        );
        let reg = Registry::from_events(&events);
        assert_eq!(reg.get("1").and_then(|e| e.state), Some(SessionState::Working));
        assert_eq!(reg.get("1").map(|e| e.harness_ids.len()), Some(0));
        assert!(reg.by_harness_id("").is_none());
    }

    #[test]
    fn an_executor_without_a_starter_is_not_the_center_session() {
        let loner = rec("1", "d", Role::Executor, RoleVariant::Executor);
        let events = journal_events("nocenter", vec![created_event(&loner, "p")]);
        assert!(Registry::from_events(&events).center_session().is_none());
    }
}
