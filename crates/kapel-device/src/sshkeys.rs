//! Typed keys of an ssh device table in the local machine config, and why one is refused (R-061, R-106).

use serde::de::DeserializeOwned;
use std::fmt;
use toml::{Table, Value};

/// Why the config was refused. It never carries the content of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// The text is not TOML.
    Syntax,
    /// A key of a device is refused. A device without a usable id is named `#N`, by its position.
    Key {
        device: String,
        key: String,
        problem: &'static str,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax => f.write_str("the config is not valid TOML"),
            Self::Key { device, key, problem } => write!(f, "ssh device {device}, key {key}: {problem}"),
        }
    }
}

impl std::error::Error for ConfigError {}

pub(crate) fn refused(device: &str, key: &str, problem: &'static str) -> ConfigError {
    ConfigError::Key {
        device: device.to_string(),
        key: key.to_string(),
        problem,
    }
}

/// Takes `key` out of the table of `device`, so that the keys left at the end are the unknown ones.
#[allow(dead_code, reason = "the reader of the ssh device tables, a later unit, calls it")]
pub(crate) fn optional<T: DeserializeOwned>(
    table: &mut Table,
    device: &str,
    key: &str,
) -> Result<Option<T>, ConfigError> {
    // The error of `toml` quotes the value, so it is dropped.
    let value = table.remove(key).map(Value::try_into).transpose();
    value.map_err(|_| refused(device, key, "bad value"))
}

#[allow(dead_code, reason = "the reader of the ssh device tables, a later unit, calls it")]
pub(crate) fn required<T: DeserializeOwned>(table: &mut Table, device: &str, key: &str) -> Result<T, ConfigError> {
    optional(table, device, key)?.ok_or_else(|| refused(device, key, "missing"))
}

/// Absolute on the device (`/x` or `C:/x`) and safe to put between double quotes in its shell.
#[allow(dead_code, reason = "the reader of the ssh device tables, a later unit, calls it")]
pub(crate) fn good_root(root: &str) -> bool {
    let absolute = match root.as_bytes() {
        [b'/', _, ..] => true,
        [drive, b':', b'/', _, ..] => drive.is_ascii_alphabetic(),
        _ => false,
    };
    absolute
        && !root.ends_with('/')
        && !root.contains(['\\', '"', '%', '\n', '\r'])
        && root.split('/').all(|part| part != "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_root_takes_only_a_safe_absolute_folder() {
        assert!(good_root("/work"));
        assert!(good_root("C:/work"));
        for bad in [
            "", "/", "work", "C:/", "C:work", "1:/work", "/work/", "/a\\b", "/a\"b", "/a%b", "/a\nb", "/a/../b", "/..",
        ] {
            assert!(!good_root(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_bad_value_is_refused_without_quoting_it() {
        let mut table = Table::new();
        table.insert("port".into(), Value::from("hidden-value"));
        let error = required::<u16>(&mut table, "dev-a", "port").unwrap_err();
        assert_eq!(error, refused("dev-a", "port", "bad value"));
        assert_eq!(error.to_string(), "ssh device dev-a, key port: bad value");
        assert!(!format!("{error:?}").contains("hidden-value"));
    }

    #[test]
    fn a_missing_key_is_refused_only_when_required() {
        let mut table = Table::new();
        assert_eq!(optional::<u16>(&mut table, "dev-a", "port"), Ok(None));
        let missing = refused("dev-a", "port", "missing");
        assert_eq!(required::<u16>(&mut table, "dev-a", "port"), Err(missing));
    }
}
