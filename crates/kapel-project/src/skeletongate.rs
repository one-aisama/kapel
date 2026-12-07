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

/// The derived steps first, each replaced by at most one owner step that is the same step; the other
/// owner steps follow, none lost. Matches by name are taken before matches by command (R-110).
/// A replacing step stays heavy, so it still runs through the run limiter; the others keep their mark.
pub fn merge_owner(derived: Vec<GateStep>, mut owner: Vec<GateStep>) -> Vec<GateStep> {
    let mut taken: Vec<Option<GateStep>> = derived
        .iter()
        .map(|d| take(&mut owner, |o| same_name(&d.name, &o.name)))
        .collect();
    for (d, slot) in derived.iter().zip(&mut taken) {
        if slot.is_none() {
            *slot = take(&mut owner, |o| o.run.trim() == d.run.trim());
        }
    }
    let mut merged: Vec<GateStep> = derived
        .into_iter()
        .zip(taken)
        .map(|(d, slot)| slot.map_or(d, |o| GateStep { heavy: true, ..o }))
        .collect();
    merged.append(&mut owner);
    merged
}

/// Equal names, or the derived `lint` and `test` against the owner's `linter` and `tests`.
fn same_name(derived: &str, owner: &str) -> bool {
    derived == owner || matches!((derived, owner), ("lint", "linter") | ("test", "tests"))
}

/// Removes and returns the first step that fits.
fn take(steps: &mut Vec<GateStep>, fits: impl Fn(&GateStep) -> bool) -> Option<GateStep> {
    let at = steps.iter().position(fits)?;
    Some(steps.remove(at))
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
        assert!(merged[2].heavy && merged[2].timeout == 60);
        assert_eq!(merged[3], owner("deploy", "d"));
    }

    #[test]
    fn owner_build_linter_tests_replace_the_derived_steps() {
        let derived = derive_gate(RUST).unwrap_or_default();
        let steps = vec![
            owner("build", "make"),
            owner("linter", "make lint"),
            owner("tests", "make check"),
        ];
        let merged = merge_owner(derived, steps.clone());
        let want: Vec<GateStep> = steps.into_iter().map(|s| GateStep { heavy: true, ..s }).collect();
        assert_eq!(merged, want);
    }

    #[test]
    fn owner_step_with_the_same_command_replaces_only_one() {
        let derived = derive_gate(RUST).unwrap_or_default();
        let steps = vec![owner("unit", " cargo test "), owner("again", "cargo test")];
        let merged = merge_owner(derived, steps);
        let want = [
            ("build", "cargo build"),
            ("lint", "cargo clippy"),
            ("unit", " cargo test "),
            ("again", "cargo test"),
        ];
        assert_eq!(pairs(&merged), want);
    }

    #[test]
    fn a_name_match_comes_before_a_command_match() {
        let derived = derive_gate(RUST).unwrap_or_default();
        let steps = vec![owner("other", "cargo build"), owner("build", "make")];
        let merged = merge_owner(derived, steps);
        let want = [
            ("build", "make"),
            ("lint", "cargo clippy"),
            ("test", "cargo test"),
            ("other", "cargo build"),
        ];
        assert_eq!(pairs(&merged), want);
    }
}
