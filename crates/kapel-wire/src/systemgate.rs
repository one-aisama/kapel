//! Required systems of the gate from the project setting, and each system's gate mark in the journal (R-133, R-055, R-106).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_device::card::Os;
use kapel_gate::mark::GateMark;
use kapel_gate::required::{RequiredError, RequiredSystems, system_name};
use kapel_gate::results::Recorded;
use kapel_gate::systemstore::OsResultStore;
use kapel_metrics::settings::Settings;
use kapel_model::Role;
use serde_json::json;

/// The journal kind of the gate mark of one system.
const RESULT_KIND: &str = "system_gate_result";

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
    [Os::Linux, Os::Windows, Os::Macos]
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
    store: &mut OsResultStore,
    unit: &str,
    system: Os,
    mark: GateMark,
) -> Result<Recorded, CoreError> {
    let value = serde_json::to_value(&mark).map_err(|e| CoreError::JournalFault(e.to_string()))?;
    let data = json!({"system": system_name(system), "mark": value});
    core.record(draft(RESULT_KIND, Role::Program, Some(unit), data))?;
    Ok(store.record(system, mark))
}

/// Rebuilds the per-system store from the journal; an unreadable event is never skipped.
pub fn system_store(events: &[kapel_journal::Recorded]) -> Result<OsResultStore, SystemLogError> {
    let mut store = OsResultStore::default();
    let results = events
        .iter()
        .map(kapel_journal::Recorded::event)
        .filter(|e| e.kind == RESULT_KIND && e.who.role == Role::Program);
    for event in results {
        let error = SystemLogError { seq: event.seq };
        let data = event.data.as_ref().ok_or(error)?;
        let system = data["system"].as_str().and_then(|word| parse(word).ok());
        let mark = serde_json::from_value(data["mark"].clone()).map_err(|_| error)?;
        store.record(system.ok_or(error)?, mark);
    }
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use Os::{Linux, Windows};
    use kapel_gate::mark::Fingerprint;
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_metrics::settings::SettingsError;
    use kapel_model::RunOutcome;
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

    /// Records the runs through a real journal, reopens it and gives both gate marks: live, rebuilt.
    fn replayed(name: &str, runs: &[(Os, i32)]) -> Result<(GateMark, GateMark), Box<dyn Error>> {
        let dir = TestDir::new("systemgate", name)?;
        let path = dir.join("journal.jsonl");
        let mut core = Core::open(&path)?;
        let mut live = OsResultStore::default();
        for &(system, exit) in runs {
            record_system_mark(&mut core, &mut live, "U-1", system, mark(exit))?;
        }
        drop(core);
        let rebuilt = system_store(Core::open(&path)?.events_after(0))?;
        let required = RequiredSystems::new(vec![Linux, Windows])?;
        Ok((live.gate_mark(&fp(), &required), rebuilt.gate_mark(&fp(), &required)))
    }

    #[test]
    fn rebuilt_store_gives_the_same_gate_mark() -> Result<(), Box<dyn Error>> {
        let (live, rebuilt) = replayed("same", &[(Linux, 0), (Windows, 1)])?;
        assert_eq!(rebuilt.failed_steps(), ["windows: test"]);
        assert_eq!(rebuilt, live);
        Ok(())
    }

    #[test]
    fn green_then_red_stays_red_after_replay() -> Result<(), Box<dyn Error>> {
        let (_, rebuilt) = replayed("flaky", &[(Linux, 0), (Windows, 0), (Windows, 1)])?;
        assert_eq!(rebuilt.outcome(), RunOutcome::Red);
        Ok(())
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
            core.record(draft(RESULT_KIND, Role::Program, Some("U-1"), data))?;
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
}
