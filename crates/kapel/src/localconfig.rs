//! The local machine config of `kapel serve`: its text and the Claude Code pin (R-008, R-053, R-106).

use crate::sessiontask::Pin;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::PathBuf;

/// The text of the local config under `$XDG_CONFIG_HOME`, else `$HOME/.config`; empty with no file or no home.
pub fn local_config_text(env: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let set = |name| env(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let base = set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|home| home.join(".config")));
    let Some(path) = base.map(|base| base.join("kapel/config.toml")) else {
        return Ok(String::new());
    };
    match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        text => text.map_err(|error| format!("{}: {error}", path.display())),
    }
}

/// The pin of this device: the `claude_version` key of the local config text, else the `probed` version, and its
/// `required_capabilities`; None when there is neither. Other keys are ignored, a wrong type is an error.
pub fn local_pin(config_text: &str, probed: Option<String>) -> Result<Option<Pin>, String> {
    let table: toml::Table = toml::from_str(config_text).map_err(|e| format!("cannot read the local config: {e}"))?;
    let text = |value: &toml::Value| value.as_str().map(str::to_string);
    let version = match table.get("claude_version") {
        None => probed,
        Some(value) => Some(text(value).ok_or("claude_version must be a string")?),
    };
    let required = match table.get("required_capabilities") {
        None => Vec::new(),
        Some(value) => value
            .as_array()
            .and_then(|list| list.iter().map(text).collect::<Option<Vec<_>>>())
            .ok_or("required_capabilities must be a list of strings")?,
    };
    Ok((version.is_some() || !required.is_empty()).then_some(Pin { version, required }))
}

/// The `connection_dirs` table of the local config text: connection name to the Claude Code config folder of
/// that login on this device (R-140). Empty without the table, a wrong type is an error.
pub fn connection_dirs(config_text: &str) -> Result<HashMap<String, String>, String> {
    let table: toml::Table = toml::from_str(config_text).map_err(|e| format!("cannot read the local config: {e}"))?;
    let Some(value) = table.get("connection_dirs") else {
        return Ok(HashMap::new());
    };
    let folder = |(name, dir): (&String, &toml::Value)| Some((name.clone(), dir.as_str()?.to_string()));
    value
        .as_table()
        .and_then(|dirs| dirs.iter().map(folder).collect::<Option<HashMap<_, _>>>())
        .ok_or_else(|| "connection_dirs must be a table of strings".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn the_local_config_is_the_xdg_file_or_empty() -> Outcome {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-localconfig-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let root = dir.0.to_string_lossy().into_owned();
        let env = |name: &str| (name == "XDG_CONFIG_HOME").then(|| root.clone());
        assert_eq!(local_config_text(&env)?, "");
        std::fs::create_dir_all(dir.0.join("kapel"))?;
        std::fs::write(dir.0.join("kapel/config.toml"), "limiter = []")?;
        assert_eq!(local_config_text(&env)?, "limiter = []");
        assert_eq!(local_config_text(&|_| None)?, "");
        Ok(())
    }

    /// The version and the required capabilities of a pin.
    type Parts = (Option<String>, Vec<String>);

    fn pin_of(config_text: &str, probed: Option<&str>) -> Result<Option<Parts>, String> {
        let pin = local_pin(config_text, probed.map(str::to_string))?;
        Ok(pin.map(|pin| (pin.version, pin.required)))
    }

    #[test]
    fn the_pin_keys_are_parsed_and_a_wrong_type_is_an_error() -> Outcome {
        let both = "limiter = []\nclaude_version = \"1.2.3\"\nrequired_capabilities = [\"a\", \"b\"]";
        let expected = (Some("1.2.3".to_string()), vec!["a".to_string(), "b".to_string()]);
        assert_eq!(pin_of(both, None)?, Some(expected));
        let required_only = pin_of("required_capabilities = [\"a\"]", None)?;
        assert_eq!(required_only, Some((None, vec!["a".to_string()])));
        for bad in [
            "claude_version = 2",
            "required_capabilities = \"a\"",
            "required_capabilities = [\"a\", 1]",
            "not toml",
        ] {
            assert!(pin_of(bad, Some("1.0")).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn the_configured_version_wins_over_the_probed_one() -> Outcome {
        let configured = pin_of("claude_version = \"1.2.3\"", Some("2.0.0"))?;
        assert_eq!(configured, Some((Some("1.2.3".to_string()), Vec::new())));
        let probed = pin_of("", Some("2.0.0"))?;
        assert_eq!(probed, Some((Some("2.0.0".to_string()), Vec::new())));
        Ok(())
    }

    #[test]
    fn the_connection_folders_are_parsed_and_a_wrong_type_is_an_error() -> Outcome {
        let dirs = connection_dirs("[connection_dirs]\nfirst = \"/logins/first\"")?;
        assert_eq!(
            dirs,
            HashMap::from([("first".to_string(), "/logins/first".to_string())])
        );
        assert!(connection_dirs("limiter = []")?.is_empty());
        for bad in ["connection_dirs = \"a\"", "connection_dirs = { first = 1 }", "not toml"] {
            assert!(connection_dirs(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn with_neither_there_is_no_pin() -> Outcome {
        assert_eq!(pin_of("limiter = []", None)?, None);
        assert_eq!(pin_of("required_capabilities = []", None)?, None);
        Ok(())
    }
}
