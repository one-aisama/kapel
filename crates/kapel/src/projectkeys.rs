//! Project keys named in the local config: which core variable holds each key, never the value.

use serde::Deserialize;
use std::fmt;

/// One key of a project: the name the session sees and the core variable that holds the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySpec {
    pub project: String,
    pub name: String,
    pub env: String,
}

/// A key value read from the core; Debug shows the name only.
pub struct KeyValue {
    pub name: String,
    pub value: String,
}

impl fmt::Debug for KeyValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyValue")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Raw {
    project: Option<String>,
    name: Option<String>,
    env: Option<String>,
}

#[derive(Deserialize)]
struct Config {
    #[serde(default)]
    project_key: Vec<Raw>,
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// The keys the config lists for `project`; entries of other projects are skipped.
pub fn keys_of(config_text: &str, project: &str) -> Result<Vec<KeySpec>, String> {
    let config: Config = toml::from_str(config_text).map_err(|e| format!("cannot read the local config: {e}"))?;
    let mut specs: Vec<KeySpec> = Vec::new();
    for (i, raw) in config.project_key.into_iter().enumerate() {
        let entry = format!("project_key entry {}", i + 1);
        let owner = raw.project.ok_or_else(|| format!("{entry}: missing project"))?;
        let name = raw.name.ok_or_else(|| format!("{entry}: missing name"))?;
        let env = raw.env.ok_or_else(|| format!("{entry}: missing env"))?;
        if owner != project {
            continue;
        }
        if !valid_name(&name) {
            return Err(format!("{entry}: bad name {name:?}, expected [A-Z_][A-Z0-9_]*"));
        }
        if specs.iter().any(|s| s.name == name) {
            return Err(format!("{entry}: duplicate name {name}"));
        }
        specs.push(KeySpec {
            project: owner,
            name,
            env,
        });
    }
    Ok(specs)
}

/// Reads the value of each key through `lookup`; an unset, empty or multi-line value is an error.
pub fn read_values(specs: &[KeySpec], lookup: impl Fn(&str) -> Option<String>) -> Result<Vec<KeyValue>, String> {
    let mut out = Vec::new();
    for spec in specs {
        let value = lookup(&spec.env).ok_or_else(|| format!("key {}: variable {} is not set", spec.name, spec.env))?;
        if value.is_empty() {
            return Err(format!("key {}: variable {} is empty", spec.name, spec.env));
        }
        if value.contains(['\r', '\n']) {
            return Err(format!("key {}: variable {} holds a line break", spec.name, spec.env));
        }
        out.push(KeyValue {
            name: spec.name.clone(),
            value,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "[[project_key]]\nproject = \"a\"\nname = \"TOKEN_A\"\nenv = \"CORE_A\"\n\n[[project_key]]\nproject = \"b\"\nname = \"TOKEN_B\"\nenv = \"CORE_B\"\n";

    fn spec(name: &str, env: &str) -> KeySpec {
        KeySpec {
            project: "a".into(),
            name: name.into(),
            env: env.into(),
        }
    }

    #[test]
    fn projects_are_told_apart() {
        let a = keys_of(CONFIG, "a").unwrap_or_default();
        assert_eq!(a, vec![spec("TOKEN_A", "CORE_A")]);
        assert_eq!(keys_of(CONFIG, "b").unwrap_or_default().len(), 1);
        assert!(keys_of(CONFIG, "c").unwrap_or_default().is_empty());
    }

    #[test]
    fn bad_entries_are_errors() {
        let bad = "[[project_key]]\nproject = \"a\"\nname = \"low\"\nenv = \"X\"\n";
        assert!(keys_of(bad, "a").is_err_and(|e| e.contains("entry 1") && e.contains("bad name")));
        let missing = "[[project_key]]\nproject = \"a\"\nname = \"K\"\n";
        assert!(keys_of(missing, "a").is_err_and(|e| e.contains("missing env")));
        let dup = format!("{CONFIG}[[project_key]]\nproject = \"a\"\nname = \"TOKEN_A\"\nenv = \"Y\"\n");
        assert!(keys_of(&dup, "a").is_err_and(|e| e.contains("entry 3") && e.contains("duplicate")));
    }

    #[test]
    fn values_are_checked_and_hidden() {
        let specs = [spec("K", "E")];
        let found = read_values(&specs, |_| Some("s3cret".into())).unwrap_or_default();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].value, "s3cret");
        assert!(!format!("{found:?}").contains("s3cret"));
        for value in [
            None,
            Some(String::new()),
            Some("s3cret\nx".to_string()),
            Some("s3cret\r".to_string()),
        ] {
            let err = read_values(&specs, |_| value.clone()).err().unwrap_or_default();
            assert!(err.contains("key K") && !err.contains("s3cret"), "{err}");
        }
    }
}
