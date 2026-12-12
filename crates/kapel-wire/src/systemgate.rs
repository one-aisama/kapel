//! Required systems of the gate from the project setting, each system's gate mark in the journal, and a unit settled by the mark over all required systems (R-133, R-055, R-106, R-050, R-058).

use crate::base::draft_in;
use crate::gateresult::{record_gate_result, settle_at_gate};
use crate::status::MoveRecordError;
use kapel_core::core::{Core, CoreError};
use kapel_device::card::Os;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::required::{RequiredError, RequiredSystems, system_name};
use kapel_gate::results::Recorded;
use kapel_gate::review::Verdict;
use kapel_gate::systemstore::OsResultStore;
use kapel_metrics::settings::Settings;
use kapel_model::{Role, RunOutcome, UnitStatus};
use serde_json::json;
use std::collections::BTreeMap;

/// The journal kind of the gate mark of one system.
const RESULT_KIND: &str = "system_gate_result";

const ITEM_KIND: &str = "inbox_item_added";
const RELEASE_KIND: &str = "inbox_item_answered";

/// Why the project setting does not give the required systems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequiredSettingError {
    /// The project has not set the list.
    NotSet,
    /// A word of the list names no system.
    UnknownSystem(String),
    /// The systems do not form a valid list.
    Invalid(RequiredError),
}

impl std::fmt::Display for RequiredSettingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotSet => f.write_str("the setting required_systems is not set"),
            Self::UnknownSystem(word) => write!(f, "unknown system in required_systems: {word}"),
            Self::Invalid(error) => write!(f, "invalid required_systems: {error}"),
        }
    }
}

impl std::error::Error for RequiredSettingError {}

/// Reads the list setting `required_systems` and checks it.
pub fn required_systems(settings: &Settings) -> Result<RequiredSystems, RequiredSettingError> {
    let words = settings
        .get_list("required_systems")
        .ok_or(RequiredSettingError::NotSet)?;
    let systems = words.iter().map(|word| parse(word)).collect::<Result<_, _>>()?;
    RequiredSystems::new(systems).map_err(RequiredSettingError::Invalid)
}

/// The system whose config word is exactly this one.
fn parse(word: &str) -> Result<Os, RequiredSettingError> {
    Os::ALL
        .into_iter()
        .find(|os| system_name(*os) == word)
        .ok_or_else(|| RequiredSettingError::UnknownSystem(word.to_string()))
}

/// A `system_gate_result` event whose system or mark cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemLogError {
    pub seq: u64,
}

impl std::fmt::Display for SystemLogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unreadable {RESULT_KIND} event at seq {}", self.seq)
    }
}

impl std::error::Error for SystemLogError {}

/// Records the mark of one system in the journal, then keeps it in the store (journal first).
pub fn record_system_mark(
    core: &mut Core,
    project: &str,
    store: &mut OsResultStore,
    unit: &str,
    system: Os,
    mark: GateMark,
) -> Result<Recorded, CoreError> {
    let value = serde_json::to_value(&mark).map_err(|e| CoreError::JournalFault(e.to_string()))?;
    let data = json!({"system": system_name(system), "mark": value});
    let event = draft_in(project, RESULT_KIND, Role::Program, Some(unit), data);
    core.record(event)?;
    Ok(store.record(system, mark))
}

/// The owner releases of units in journal order: seq, project of the answered item, unit.
pub fn unit_releases(events: &[kapel_journal::Recorded]) -> impl Iterator<Item = (u64, &str, &str)> {
    let mut items = BTreeMap::new();
    events
        .iter()
        .map(kapel_journal::Recorded::event)
        .filter_map(move |event| {
            let text = |key: &str| event.data.as_ref().and_then(|d| d[key].as_str());
            if event.kind == ITEM_KIND {
                items.insert(text("id")?, event.project.as_str());
            }
            let owner = event.kind == RELEASE_KIND && event.who.role == Role::Owner;
            let unit = text("unit_to_release").filter(|_| owner)?;
            let asked = text("item_id").and_then(|id| items.get(id).copied());
            Some((event.seq, asked.unwrap_or(event.project.as_str()), unit))
        })
}

/// Rebuilds the per-system store from the journal; an unreadable event is never skipped.
pub fn system_store(events: &[kapel_journal::Recorded]) -> Result<OsResultStore, SystemLogError> {
    let mut store = OsResultStore::default();
    let released: BTreeMap<_, _> = unit_releases(events)
        .map(|(seq, project, unit)| ((project, unit), seq))
        .collect();
    let results = events.iter().map(kapel_journal::Recorded::event).filter(|event| {
        let unit = event.unit.as_deref();
        let release = unit.and_then(|unit| released.get(&(event.project.as_str(), unit)));
        event.kind == RESULT_KIND && event.who.role == Role::Program && release.is_none_or(|&at| at < event.seq)
    });
    for event in results {
        let error = SystemLogError { seq: event.seq };
        let data = event.data.as_ref().ok_or(error)?;
        let system = data["system"].as_str().and_then(|word| parse(word).ok());
        let mark = serde_json::from_value(data["mark"].clone()).map_err(|_| error)?;
        store.record(system.ok_or(error)?, mark);
    }
    Ok(store)
}

/// What the one mark of a commit did to the unit at the gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitSettled {
    /// A required system has no result yet, so the unit stays at the gate.
    Waiting,
    /// The unit left the gate for this status.
    Settled(UnitStatus),
}

/// Settles the unit by the mark of its commit; no result is not red, so it only records the gate result.
pub fn settle_commit(
    core: &mut Core,
    project: &str,
    unit: &str,
    mark: &GateMark,
    verdict: &Verdict,
    tip: &Fingerprint,
) -> Result<CommitSettled, MoveRecordError> {
    if mark.outcome() == RunOutcome::NoResult {
        record_gate_result(core, project, unit, mark, tip)?;
        return Ok(CommitSettled::Waiting);
    }
    settle_at_gate(core, project, unit, mark, verdict, tip).map(CommitSettled::Settled)
}

/// Why a unit was not settled over the required systems.
#[derive(Debug)]
pub enum SystemSettleError {
    Required(RequiredSettingError),
    Move(MoveRecordError),
}

impl std::fmt::Display for SystemSettleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Required(error) => write!(f, "{error}"),
            Self::Move(error) => write!(f, "cannot record the settle: {error:?}"),
        }
    }
}

impl std::error::Error for SystemSettleError {}

impl From<RequiredSettingError> for SystemSettleError {
    fn from(e: RequiredSettingError) -> Self {
        Self::Required(e)
    }
}

impl From<MoveRecordError> for SystemSettleError {
    fn from(e: MoveRecordError) -> Self {
        Self::Move(e)
    }
}

/// Settles the unit by the store's one mark of `tip` over the systems the settings require.
pub fn settle_on_systems(
    core: &mut Core,
    project: &str,
    unit: &str,
    store: &OsResultStore,
    settings: &Settings,
    verdict: &Verdict,
    tip: &Fingerprint,
) -> Result<CommitSettled, SystemSettleError> {
    let required = required_systems(settings)?;
    let mark = store.gate_mark(tip, &required);
    Ok(settle_commit(core, project, unit, &mark, verdict, tip)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::{record_answer, record_item};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use Os::{Linux, Windows};
    use kapel_gate::results::RunDecision;
    use kapel_gate::review::ReviewerFacts;
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_journal::State;
    use kapel_metrics::settings::SettingsError;
    use kapel_plan::MoveProof;
    use kapel_word::{Inbox, InboxItem, Origin, WordRecorder};
    use serde_json::Value;
    use std::error::Error;

    fn fp() -> Fingerprint {
        Fingerprint::of("abc", "1")
    }

    fn mark(exit: i32) -> GateMark {
        let steps = vec![StepResult {
            name: "test".into(),
            exit: Some(exit),
        }];
        GateMark::from_gate(&Gate { steps }, fp())
    }

    /// Records the runs through a real journal, reopens it and gives both stores: live, rebuilt.
    fn replayed(name: &str, runs: &[(Os, i32)]) -> Result<(OsResultStore, OsResultStore), Box<dyn Error>> {
        let dir = TestDir::new("systemgate", name)?;
        let path = dir.join("journal.jsonl");
        let mut core = Core::open(&path)?;
        let mut live = OsResultStore::default();
        for &(system, exit) in runs {
            record_system_mark(&mut core, "demo", &mut live, "U-1", system, mark(exit))?;
        }
        drop(core);
        let reopened = Core::open(&path)?;
        let events = reopened.events_after(0);
        let mut marks = events.iter().map(|r| r.event()).filter(|e| e.kind == RESULT_KIND);
        assert!(marks.all(|e| e.project == "demo"));
        let rebuilt = system_store(events)?;
        Ok((live, rebuilt))
    }

    #[test]
    fn rebuilt_store_gives_the_same_gate_mark() -> Result<(), Box<dyn Error>> {
        let (live, rebuilt) = replayed("same", &[(Linux, 0), (Windows, 1)])?;
        let required = RequiredSystems::new(vec![Linux, Windows])?;
        let (live, rebuilt) = (live.gate_mark(&fp(), &required), rebuilt.gate_mark(&fp(), &required));
        assert_eq!(rebuilt.failed_steps(), ["windows: test"]);
        assert_eq!(rebuilt, live);
        Ok(())
    }

    #[test]
    fn the_newer_red_is_kept_after_replay() -> Result<(), Box<dyn Error>> {
        let (live, rebuilt) = replayed("flaky", &[(Linux, 0), (Windows, 0), (Windows, 1)])?;
        let required = RequiredSystems::new(vec![Linux, Windows])?;
        assert_eq!(rebuilt.gate_mark(&fp(), &required).outcome(), RunOutcome::Red);
        assert_eq!(rebuilt.flaky(Windows), [fp()]);
        assert_eq!(rebuilt.flaky(Windows), live.flaky(Windows));
        Ok(())
    }

    #[test]
    fn a_run_without_result_leaves_no_older_red_and_the_unit_waits() -> Result<(), Box<dyn Error>> {
        let dir = TestDir::new("systemgate", "no-result")?;
        let path = dir.join("journal.jsonl");
        let mut core = Core::open(&path)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::AtGate] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let steps = [("test", Some(0)), ("deps", None)];
        let steps = steps.map(|(name, exit)| StepResult {
            name: name.into(),
            exit,
        });
        let again = GateMark::from_gate(&Gate { steps: steps.into() }, fp());
        let mut live = OsResultStore::default();
        record_system_mark(&mut core, "demo", &mut live, "U-1", Linux, mark(1))?;
        record_system_mark(&mut core, "demo", &mut live, "U-1", Linux, again)?;
        drop(core);
        let mut core = Core::open(&path)?;
        let rebuilt = system_store(core.events_after(0))?;
        assert_eq!(rebuilt.decide(Linux, &fp()), live.decide(Linux, &fp()));
        let mut settings = Settings::default();
        let words = [system_name(Linux).to_string()];
        settings.change_list("required_systems", &words, "owner", "start", 1)?;
        let to = settle_on_systems(&mut core, "demo", "U-1", &rebuilt, &settings, &accepted()?, &fp())?;
        assert_eq!(to, CommitSettled::Waiting);
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let gate = events.rfind(|e| e.kind == "gate_result").and_then(|e| e.data.clone());
        let gate = gate.ok_or("no gate_result")?;
        assert_eq!(gate["outcome"], json!(RunOutcome::NoResult));
        assert_eq!(gate["failed_steps"], json!([]));
        Ok(())
    }

    #[test]
    fn a_release_removes_the_earlier_marks_of_that_unit_on_every_system() -> Result<(), Box<dyn Error>> {
        let dir = TestDir::new("systemgate", "release")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut live = OsResultStore::default();
        record_system_mark(&mut core, "demo", &mut live, "U-1", Linux, mark(1))?;
        record_system_mark(&mut core, "demo", &mut live, "U-1", Windows, mark(1))?;
        release(&mut core, "q1", "other", "U-1")?;
        release(&mut core, "q2", "demo", "U-2")?;
        let kept = system_store(core.events_after(0))?;
        assert_eq!(kept.results(&fp()).len(), 2);
        release(&mut core, "q3", "demo", "U-1")?;
        assert!(system_store(core.events_after(0))?.results(&fp()).is_empty());
        record_system_mark(&mut core, "demo", &mut live, "U-1", Linux, mark(0))?;
        let rebuilt = system_store(core.events_after(0))?;
        assert_eq!(rebuilt.decide(Linux, &fp()), RunDecision::Reuse(mark(0)));
        assert_eq!(rebuilt.decide(Windows, &fp()), RunDecision::Start);
        Ok(())
    }

    /// Asks the owner about the unit of the project and records the answer as the product does.
    fn release(core: &mut Core, id: &str, project: &str, unit: &str) -> Result<(), Box<dyn Error>> {
        let options = vec!["a".to_string(), "b".to_string()];
        let item = InboxItem::question(id, project, "Which?", unit, options, 0, Some(unit.into()));
        let item = item.map_err(|e| format!("{e:?}"))?;
        record_item(core, &item)?;
        let mut inbox = Inbox::default();
        inbox.add(item).map_err(|e| format!("{e:?}"))?;
        let origin = Origin::OwnerPanel { panel: "main".into() };
        let mut words = WordRecorder::new();
        let answer = inbox.answer(id, origin, Some(1), "again".into(), 5, None, None, &mut words);
        Ok(record_answer(core, &answer.map_err(|e| format!("{e:?}"))?)?)
    }

    #[test]
    fn malformed_event_is_an_error_with_its_seq() -> Result<(), Box<dyn Error>> {
        let dir = TestDir::new("systemgate", "malformed")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let good = serde_json::to_value(mark(1))?;
        for data in [
            json!({"mark": good}),
            json!({"system": "beos", "mark": good}),
            json!({"system": "linux"}),
            json!({"system": "linux", "mark": {"outcome": "red"}}),
        ] {
            let seq = core.next_seq()?;
            core.record(draft_in("demo", RESULT_KIND, Role::Program, Some("U-1"), data))?;
            let result = system_store(core.events_after(seq - 1));
            assert_eq!(result.err(), Some(SystemLogError { seq }));
        }
        Ok(())
    }

    fn read(words: &[&str]) -> Result<Result<RequiredSystems, RequiredSettingError>, SettingsError> {
        let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        let mut settings = Settings::default();
        settings.change_list("required_systems", &words, "owner", "start", 1)?;
        Ok(required_systems(&settings))
    }

    #[test]
    fn linux_and_windows_are_read_in_order() -> Result<(), SettingsError> {
        for order in [[Os::Linux, Os::Windows], [Os::Windows, Os::Linux]] {
            let required = read(&order.map(system_name))?;
            assert_eq!(required.as_ref().map(RequiredSystems::systems), Ok(&order[..]));
        }
        Ok(())
    }

    #[test]
    fn unset_list_is_not_set() {
        assert_eq!(
            required_systems(&Settings::default()),
            Err(RequiredSettingError::NotSet)
        );
    }

    #[test]
    fn unknown_word_is_refused_and_named() -> Result<(), SettingsError> {
        for word in ["beos", "Linux"] {
            let error = RequiredSettingError::UnknownSystem(word.to_string());
            assert!(error.to_string().ends_with(word), "{error}");
            assert_eq!(read(&["windows", word])?, Err(error));
        }
        Ok(())
    }

    #[test]
    fn repeated_system_is_invalid() -> Result<(), SettingsError> {
        let error = RequiredSettingError::Invalid(RequiredError::Duplicate(Os::Linux));
        assert_eq!(read(&["linux", "windows", "linux"])?, Err(error));
        Ok(())
    }

    /// Settles U-1, moved to AtGate on a real journal, with an accepted verdict over these runs;
    /// gives the answer, the unit's status and the data of the last gate result.
    fn settled(name: &str, runs: &[(Os, i32)]) -> Result<(CommitSettled, Option<UnitStatus>, Value), Box<dyn Error>> {
        let dir = TestDir::new("systemgate", name)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::AtGate] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let mut store = OsResultStore::default();
        for &(system, exit) in runs {
            store.record(system, mark(exit));
        }
        let mut settings = Settings::default();
        let words = [Linux, Windows].map(|os| system_name(os).to_string());
        settings.change_list("required_systems", &words, "owner", "start", 1)?;
        let to = settle_on_systems(&mut core, "demo", "U-1", &store, &settings, &accepted()?, &fp())
            .map_err(|e| format!("{e:?}"))?;
        let status = State::from_events(core.events_after(0)).status_in("demo", "U-1");
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let gate = events.rfind(|e| e.kind == "gate_result").and_then(|e| e.data.clone());
        Ok((to, status, gate.ok_or("no gate_result")?))
    }

    fn accepted() -> Result<Verdict, Box<dyn Error>> {
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        Ok(Verdict::record(&facts, fp(), true, "text").map_err(|e| format!("{e:?}"))?)
    }

    #[test]
    fn windows_red_sends_the_unit_to_rework_and_names_windows() -> Result<(), Box<dyn Error>> {
        let (to, status, gate) = settled("settle-red", &[(Linux, 0), (Windows, 1)])?;
        assert_eq!(to, CommitSettled::Settled(UnitStatus::Running));
        assert_eq!(status, Some(UnitStatus::Running));
        assert_eq!(gate["failed_steps"], json!(["windows: test"]));
        Ok(())
    }

    #[test]
    fn both_green_gives_the_merge_queue() -> Result<(), Box<dyn Error>> {
        let (to, status, _) = settled("settle-green", &[(Linux, 0), (Windows, 0)])?;
        assert_eq!(to, CommitSettled::Settled(UnitStatus::InMergeQueue));
        assert_eq!(status, Some(UnitStatus::InMergeQueue));
        Ok(())
    }

    #[test]
    fn windows_missing_waits_at_the_gate() -> Result<(), Box<dyn Error>> {
        let (to, status, gate) = settled("settle-wait", &[(Linux, 0)])?;
        assert_eq!(to, CommitSettled::Waiting);
        assert_eq!(status, Some(UnitStatus::AtGate));
        assert_eq!(gate["outcome"], json!(RunOutcome::NoResult));
        Ok(())
    }

    #[test]
    fn unset_required_systems_is_an_error_and_records_nothing() -> Result<(), Box<dyn Error>> {
        let dir = TestDir::new("systemgate", "settle-unset")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let (store, settings) = (OsResultStore::default(), Settings::default());
        let before = core.events_after(0).len();
        let result = settle_on_systems(&mut core, "demo", "U-1", &store, &settings, &accepted()?, &fp());
        assert!(matches!(
            result,
            Err(SystemSettleError::Required(RequiredSettingError::NotSet))
        ));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn unset_setting_error_shows_the_setting_text() {
        let error: Box<dyn Error> = Box::new(SystemSettleError::from(RequiredSettingError::NotSet));
        assert_eq!(error.to_string(), RequiredSettingError::NotSet.to_string());
    }
}
