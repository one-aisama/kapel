//! The ssh devices of the local machine config: its `[[ssh_device]]` tables (R-061, R-073, R-106).

use crate::card::{DeviceId, Kind};
use crate::ssh::{SshTarget, TargetError};
use crate::sshkeys::{ConfigError, good_root, optional, refused, required};
use std::path::PathBuf;
use toml::Table;

/// One device reached over ssh, as the local config describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshDevice {
    pub id: DeviceId,
    pub target: SshTarget,
    /// The folder on the device where Kapel keeps its work.
    pub root: String,
    pub projects: Vec<String>,
    pub env_version: String,
    pub kind: Kind,
    /// The command prefix of the run limiter; empty when there is none.
    pub limiter: Vec<String>,
    pub busy_code: i32,
}

/// One table: the device and its own Claude Code version, when it pins one.
fn device(mut table: Table, position: &str) -> Result<(SshDevice, Option<String>), ConfigError> {
    let id: String = required(&mut table, position, "id")?;
    let id = DeviceId::new(id).map_err(|_| refused(position, "id", "empty"))?;
    let (table, name) = (&mut table, id.as_str());
    let user: String = required(table, name, "user")?;
    let address: String = required(table, name, "address")?;
    let key: PathBuf = required(table, name, "key")?;
    let port = optional(table, name, "port")?;
    let target = SshTarget::new(&user, &address, key, port).map_err(|error| {
        let key = match error {
            TargetError::User => "user",
            TargetError::Address => "address",
            TargetError::KeyPath => "key",
            TargetError::Port => "port",
        };
        refused(name, key, "bad value")
    })?;
    let program: Option<String> = optional(table, name, "ssh")?;
    let root: String = required(table, name, "root")?;
    if !good_root(&root) {
        return Err(refused(name, "root", "bad value"));
    }
    let projects = required(table, name, "projects")?;
    let env_version = required(table, name, "env_version")?;
    let kind = optional(table, name, "kind")?.unwrap_or(Kind::Own);
    let limiter = optional(table, name, "limiter")?.unwrap_or_default();
    let busy_code = optional(table, name, "limiter_busy_code")?.unwrap_or(78);
    let pin: Option<String> = optional(table, name, "claude_version")?;
    if pin.as_deref().is_some_and(|version| version.trim().is_empty()) {
        return Err(refused(name, "claude_version", "empty"));
    }
    if let Some(unknown) = table.keys().next() {
        return Err(refused(name, unknown, "unknown key"));
    }
    let device = SshDevice {
        target: target.with_program(program.as_deref().unwrap_or("ssh")),
        id,
        root,
        projects,
        env_version,
        kind,
        limiter,
        busy_code,
    };
    Ok((device, pin))
}

/// The `[[ssh_device]]` tables of the local machine config; its other top-level keys are ignored.
pub fn parse_ssh_devices(config_text: &str) -> Result<Vec<SshDevice>, ConfigError> {
    Ok(entries(config_text)?.into_iter().map(|(device, _)| device).collect())
}

/// The `claude_version` of the ssh device `device_id`; None when it pins none or no table has that id.
pub fn device_claude_version(config_text: &str, device_id: &str) -> Result<Option<String>, ConfigError> {
    let mut found = entries(config_text)?.into_iter();
    Ok(found
        .find(|(device, _)| device.id.as_str() == device_id)
        .and_then(|(_, pin)| pin))
}

fn entries(config_text: &str) -> Result<Vec<(SshDevice, Option<String>)>, ConfigError> {
    let mut config: Table = config_text.parse().map_err(|_| ConfigError::Syntax)?;
    let Some(value) = config.remove("ssh_device") else {
        return Ok(Vec::new());
    };
    let tables: Vec<Table> = value
        .try_into()
        .map_err(|_| refused("#1", "ssh_device", "not a list of tables"))?;
    let mut devices: Vec<(SshDevice, Option<String>)> = Vec::new();
    for (index, table) in tables.into_iter().enumerate() {
        let next = device(table, &format!("#{}", index + 1))?;
        if devices.iter().any(|(seen, _)| seen.id == next.0.id) {
            return Err(refused(next.0.id.as_str(), "id", "duplicate"));
        }
        devices.push(next);
    }
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key path that is absolute on Linux and on Windows; no file is needed.
    fn key() -> PathBuf {
        std::env::temp_dir().join("test-key")
    }

    fn minimal() -> String {
        format!(
            "id = 'dev-a'\nuser = 'user'\naddress = 'host'\nkey = '{}'\n\
             root = '/work'\nprojects = ['proj-a']\nenv_version = '0.1'\n",
            key().display()
        )
    }

    fn parsed(text: &str) -> Result<SshDevice, ConfigError> {
        device(text.parse().unwrap(), "#1").map(|(device, _)| device)
    }

    fn expected() -> SshDevice {
        SshDevice {
            id: DeviceId::new("dev-a").unwrap(),
            target: SshTarget::new("user", "host", key(), None).unwrap(),
            root: "/work".into(),
            projects: vec!["proj-a".into()],
            env_version: "0.1".into(),
            kind: Kind::Own,
            limiter: Vec::new(),
            busy_code: 78,
        }
    }

    #[test]
    fn a_minimal_entry_gets_the_defaults() {
        assert_eq!(parsed(&minimal()), Ok(expected()));
    }

    #[test]
    fn a_full_entry_keeps_every_value() {
        let full = "port = 2222\nkind = 'cloud'\nlimiter = ['limit', '--']\n\
                    limiter_busy_code = 9\nssh = 'fake-ssh'\n";
        let text = minimal().replace("/work", "C:/work") + full;
        let target = SshTarget::new("user", "host", key(), Some(2222)).unwrap();
        let full = SshDevice {
            target: target.with_program("fake-ssh"),
            root: "C:/work".into(),
            kind: Kind::Cloud,
            limiter: vec!["limit".into(), "--".into()],
            busy_code: 9,
            ..expected()
        };
        assert_eq!(parsed(&text), Ok(full));
    }

    #[test]
    fn each_bad_value_is_refused_by_device_and_key() {
        for (from, to, device, key) in [
            ("'dev-a'", "''", "#1", "id"),
            ("id = 'dev-a'\n", "", "#1", "id"),
            ("'user'", "'-x'", "dev-a", "user"),
            ("'host'", "'a b'", "dev-a", "address"),
            ("key = '", "key = 'relative' #", "dev-a", "key"),
            ("env_version = '0.1'", "", "dev-a", "env_version"),
            ("['proj-a']", "'proj-a'", "dev-a", "projects"),
            ("'/work'", "'work'", "dev-a", "root"),
            ("root", "port = 0\nroot", "dev-a", "port"),
            ("root", "kind = 'x'\nroot", "dev-a", "kind"),
            ("root", "extra = 1\nroot", "dev-a", "extra"),
        ] {
            let error = parsed(&minimal().replace(from, to)).unwrap_err();
            let named = matches!(&error, ConfigError::Key { device: d, key: k, .. } if d == device && k == key);
            assert!(named, "{to:?}: {error}");
        }
    }

    #[test]
    fn a_table_may_pin_its_own_claude_version() {
        let plain = format!("[[ssh_device]]\n{}", minimal());
        let pinned = plain.replace("dev-a", "dev-b") + "claude_version = '1.2.3'\n";
        let text = format!("claude_version = '9.9.9'\n{plain}{pinned}");
        assert_eq!(parse_ssh_devices(&text).map(|devices| devices.len()), Ok(2));
        assert_eq!(device_claude_version(&text, "dev-b"), Ok(Some("1.2.3".into())));
        assert_eq!(device_claude_version(&text, "dev-a"), Ok(None));
        assert_eq!(device_claude_version(&text, "dev-c"), Ok(None));
    }

    #[test]
    fn a_bad_claude_version_is_refused_without_quoting_it() {
        for (value, problem) in [("7777", "bad value"), ("['7777']", "bad value"), ("' '", "empty")] {
            let text = format!("[[ssh_device]]\n{}claude_version = {value}\n", minimal());
            let error = refused("dev-a", "claude_version", problem);
            assert!(!error.to_string().contains("7777"));
            assert_eq!(device_claude_version(&text, "dev-a"), Err(error.clone()));
            assert_eq!(parse_ssh_devices(&text), Err(error));
        }
    }

    #[test]
    fn a_config_without_entries_has_no_devices() {
        assert_eq!(parse_ssh_devices(""), Ok(Vec::new()));
        assert_eq!(parse_ssh_devices("limiter = ['limit']\n"), Ok(Vec::new()));
    }

    #[test]
    fn two_entries_are_read_in_order_and_other_keys_are_ignored() {
        let first = format!("[[ssh_device]]\n{}", minimal());
        let second = first.replace("dev-a", "dev-b");
        let text = format!("limiter = 'other'\n{first}{second}[other]\nx = 1\n");
        let other = SshDevice {
            id: DeviceId::new("dev-b").unwrap(),
            ..expected()
        };
        assert_eq!(parse_ssh_devices(&text), Ok(vec![expected(), other]));
    }

    #[test]
    fn a_duplicate_id_bad_syntax_and_a_wrong_shape_are_refused() {
        let entry = format!("[[ssh_device]]\n{}", minimal());
        let twice = entry.repeat(2);
        assert_eq!(parse_ssh_devices(&twice), Err(refused("dev-a", "id", "duplicate")));
        assert_eq!(parse_ssh_devices("key = 'unclosed"), Err(ConfigError::Syntax));
        let shape = refused("#1", "ssh_device", "not a list of tables");
        assert_eq!(parse_ssh_devices("ssh_device = 5"), Err(shape));
    }
}
