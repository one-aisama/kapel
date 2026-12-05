//! Gate steps derived from the text of skeleton.toml, merged with the owner's steps (R-110).

use crate::localproject::GateStep;
use toml::Table;

/// Why the gate steps were not derived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeriveError {
    /// The text is not toml.
    Toml,
    /// The named key holds a value of a wrong type.
    BadValue(&'static str),
    /// No tests command.
    NoTests,
}

/// The heavy steps build, lint and test from the commands of skeleton.toml; blank keys give no step.
pub fn derive_gate(text: &str) -> Result<Vec<GateStep>, DeriveError> {
    let table: Table = text.parse().map_err(|_| DeriveError::Toml)?;
    let timeout = match table.get("timeout") {
        None => 600,
        Some(v) => v
            .as_integer()
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or(DeriveError::BadValue("timeout"))?,
    };
    let mut steps = Vec::new();
    for (key, name) in [("build", "build"), ("linter", "lint"), ("tests", "test")] {
        let command = match table.get(key) {
            None => "",
            Some(v) => v.as_str().ok_or(DeriveError::BadValue(key))?.trim(),
        };
        if command.is_empty() {
            if key == "tests" {
                return Err(DeriveError::NoTests);
            }
            continue;
        }
        steps.push(GateStep {
            name: name.to_string(),
            run: command.to_string(),
            list: None,
            heavy: true,
            windows: false,
            timeout,
        });
    }
    Ok(steps)
}

/// The derived steps first, an owner step of the same name replacing the derived one, the rest kept.
pub fn merge_owner(derived: Vec<GateStep>, owner: Vec<GateStep>) -> Vec<GateStep> {
    let mut merged: Vec<GateStep> = derived
        .into_iter()
        .map(|d| owner.iter().find(|o| o.name == d.name).cloned().unwrap_or(d))
        .collect();
    for step in owner {
        if !merged.iter().any(|m| m.name == step.name) {
            merged.push(step);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: &str = "build = \"cargo build\"\nlinter = \"cargo clippy\"\ntests = \"cargo test\"\n";
    const NODE: &str = "build = \"npm run build\"\nlinter = \"\"\ntests = \"npm test\"\ntimeout = 300\n";

    fn owner(name: &str, run: &str) -> GateStep {
        GateStep {
            name: name.to_string(),
            run: run.to_string(),
            list: None,
            heavy: false,
            windows: false,
            timeout: 60,
        }
    }

    fn pairs(steps: &[GateStep]) -> Vec<(&str, &str)> {
        steps.iter().map(|s| (s.name.as_str(), s.run.as_str())).collect()
    }

    #[test]
    fn rust_stack_follows_cargo_commands() {
        let steps = derive_gate(RUST).unwrap_or_default();
        let want = [
            ("build", "cargo build"),
            ("lint", "cargo clippy"),
            ("test", "cargo test"),
        ];
        assert_eq!(pairs(&steps), want);
        assert!(steps.iter().all(|s| s.heavy && s.timeout == 600));
    }

    #[test]
    fn node_stack_skips_blank_linter_and_takes_timeout() {
        let steps = derive_gate(NODE).unwrap_or_default();
        assert_eq!(pairs(&steps), [("build", "npm run build"), ("test", "npm test")]);
        assert!(steps.iter().all(|s| s.timeout == 300));
    }

    #[test]
    fn refuses_missing_tests_and_bad_values() {
        assert_eq!(derive_gate("build = \"make\"\n"), Err(DeriveError::NoTests));
        assert_eq!(derive_gate("tests = \"\"\n"), Err(DeriveError::NoTests));
        assert_eq!(derive_gate("tests = 5\n"), Err(DeriveError::BadValue("tests")));
        assert_eq!(
            derive_gate("tests = \"t\"\ntimeout = -1\n"),
            Err(DeriveError::BadValue("timeout"))
        );
        assert_eq!(
            derive_gate("tests = \"t\"\ntimeout = \"x\"\n"),
            Err(DeriveError::BadValue("timeout"))
        );
    }

    #[test]
    fn owner_steps_are_kept_and_same_name_wins() {
        let derived = derive_gate(RUST).unwrap_or_default();
        let merged = merge_owner(derived, vec![owner("deploy", "d"), owner("test", "my test")]);
        let want = [
            ("build", "cargo build"),
            ("lint", "cargo clippy"),
            ("test", "my test"),
            ("deploy", "d"),
        ];
        assert_eq!(pairs(&merged), want);
    }
}
