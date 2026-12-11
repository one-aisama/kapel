//! Kapel data model: closed lists of values.

pub mod outcome;
pub mod role;
pub mod status;
pub mod testdir;

pub use outcome::RunOutcome;
pub use role::{EnvValue, Role};
pub use status::{ItemStatus, UnitStatus};

/// Test helper: the keys of one table of the Russian translation file.
#[cfg(test)]
pub(crate) fn ru_keys(table: &str) -> Result<Vec<String>, toml::de::Error> {
    let doc: toml::Table = include_str!("../../../locales/ru.toml").parse()?;
    Ok(doc
        .get(table)
        .and_then(toml::Value::as_table)
        .map(|t| t.keys().cloned().collect())
        .unwrap_or_default())
}
