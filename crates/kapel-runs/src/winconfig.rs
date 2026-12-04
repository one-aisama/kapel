//! Windows gate settings of the local config and the synthetic SID of one run (R-077, R-133, R-053).

use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

/// The table `windows_gate`: the machine setup the owner's setup script made once; Kapel only uses it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WindowsGate {
    /// Name of the gate user.
    pub user: String,
    /// The protected password file, base64 text.
    pub credential: PathBuf,
    /// The entropy of the protection.
    #[serde(default)]
    pub entropy: String,
    /// The work folder of the gate.
    pub work_root: PathBuf,
    /// Folders that make the `PATH` of a step.
    #[serde(default)]
    pub path: Vec<PathBuf>,
    /// Further variables of a step.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Config {
    windows_gate: Option<WindowsGate>,
}

/// Reads the table `windows_gate` of the local config text; `None` with no table. Every path must be absolute.
pub fn parse_windows_gate(config_text: &str) -> Result<Option<WindowsGate>, String> {
    // Only the message: the full error quotes a line of the config, which may hold a secret.
    let config: Config = toml::from_str(config_text).map_err(|e| format!("local config: {}", e.message()))?;
    let Some(gate) = config.windows_gate else {
        return Ok(None);
    };
    let single = [("credential", &gate.credential), ("work_root", &gate.work_root)];
    let folders = gate.path.iter().map(|folder| ("path", folder));
    let relative = single
        .into_iter()
        .chain(folders)
        .find(|(_, path)| !path.is_absolute())
        .map(|(key, _)| key);
    if let Some(key) = relative {
        return Err(format!("local config: windows_gate.{key} must be an absolute path"));
    }
    Ok(Some(gate))
}

/// A fresh synthetic SID of one run, in the one shape accepted from `KAPEL_STEP_SID`.
pub fn run_sid() -> String {
    let state = RandomState::new();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let [a, b, c] = [0u8, 1, 2].map(|part| state.hash_one((now, std::process::id(), part)) as u32);
    format!("S-1-5-21-1801547884-{a}-{b}-{c}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = if cfg!(windows) { "C:/gate" } else { "/gate" };

    fn table() -> String {
        format!(
            "[windows_gate]\nuser = 'gate'\ncredential = '{ROOT}/secret'\nentropy = 'salt'\n\
             work_root = '{ROOT}/work'\npath = ['{ROOT}/bin']\n[windows_gate.env]\nLIB = 'libs'\n"
        )
    }

    #[test]
    fn the_whole_table_is_read() -> Result<(), String> {
        let expected = WindowsGate {
            user: "gate".into(),
            credential: format!("{ROOT}/secret").into(),
            entropy: "salt".into(),
            work_root: format!("{ROOT}/work").into(),
            path: vec![format!("{ROOT}/bin").into()],
            env: BTreeMap::from([("LIB".into(), "libs".into())]),
        };
        assert_eq!(parse_windows_gate(&table())?, Some(expected));
        Ok(())
    }

    #[test]
    fn a_missing_table_is_none() {
        assert_eq!(parse_windows_gate(""), Ok(None));
        assert_eq!(parse_windows_gate("limiter = []"), Ok(None));
    }

    #[test]
    fn a_missing_key_is_named() {
        for key in ["user", "credential", "work_root"] {
            let text = table().replace(&format!("{key} ="), "other =");
            let error = parse_windows_gate(&text).expect_err(key);
            assert!(error.contains(&format!("`{key}`")), "{error}");
        }
    }

    #[test]
    fn a_relative_path_is_named() {
        for (key, from) in [
            ("credential", format!("'{ROOT}/secret'")),
            ("work_root", format!("'{ROOT}/work'")),
            ("path", format!("'{ROOT}/bin'")),
        ] {
            let error = parse_windows_gate(&table().replace(&from, "'relative'")).expect_err(key);
            assert!(error.contains(&format!("windows_gate.{key} ")), "{error}");
        }
    }

    #[test]
    fn a_run_sid_has_the_accepted_shape_and_differs_between_runs() {
        let sid = run_sid();
        let rest = sid.strip_prefix("S-1-5-21-1801547884-").expect("prefix");
        let parts: Vec<&str> = rest.split('-').collect();
        assert_eq!(parts.len(), 3, "{sid}");
        assert!(parts.iter().all(|part| part.parse::<u32>().is_ok()), "{sid}");
        assert_ne!(sid, run_sid());
    }
}
