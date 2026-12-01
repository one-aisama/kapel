//! The required systems of the gate come from the project setting, with no default (R-133, R-106).

use kapel_device::card::Os;
use kapel_gate::required::{RequiredError, RequiredSystems, system_name};
use kapel_metrics::settings::Settings;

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

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_metrics::settings::SettingsError;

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
