//! The environment key of a gate result: the package version plus the content of the system's checks (R-055, R-135).

use crate::systemchecks::SystemCheck;
use kapel_gate::mark::Fingerprint;

/// The package version itself when the system has no checks, else the version with a stable hash
/// of every check's id and script in order, so a changed check never reuses an old result.
pub fn gate_env_key(env_version: &str, checks: &[SystemCheck]) -> String {
    if checks.is_empty() {
        return env_version.to_owned();
    }
    let hash = checks.iter().fold(String::new(), |acc, check| {
        let one = Fingerprint::of(&check.id, &check.script);
        Fingerprint::of(&acc, one.as_str()).as_str().to_owned()
    });
    format!("{env_version}+checks:{hash}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(id: &str, script: &str) -> SystemCheck {
        SystemCheck {
            id: id.into(),
            script: script.into(),
        }
    }

    #[test]
    fn the_key_is_the_version_without_checks_and_follows_every_check() {
        assert_eq!(gate_env_key("env-1", &[]), "env-1");
        let base = [check("a", "run a"), check("b", "run b")];
        let key = gate_env_key("env-1", &base);
        assert!(key.starts_with("env-1+checks:") && key.len() == "env-1+checks:".len() + 16);
        assert_eq!(key, gate_env_key("env-1", &base));
        let script = [check("a", "run a2"), check("b", "run b")];
        let id = [check("a2", "run a"), check("b", "run b")];
        let order = [check("b", "run b"), check("a", "run a")];
        for other in [&script[..], &id, &order] {
            assert_ne!(key, gate_env_key("env-1", other));
        }
    }
}
