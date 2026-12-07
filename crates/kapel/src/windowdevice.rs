//! A device of the window form written into the local machine config as an `[[ssh_device]]` table (R-061).

use kapel_device::parse_ssh_devices;
use kapel_link::DeviceDraft;
use std::io::ErrorKind;
use std::path::Path;
use toml::{Table, Value};

/// The environment version of a first device: the one a new project starts with.
const ENV_VERSION: &str = "1";

/// `config` with the drafted device appended; no project is admitted to it.
/// A leading `~` of the key path is `home`. The errors never hold the user, the address or the key path.
pub fn with_device(config: &str, draft: &DeviceDraft, home: &Path) -> Result<String, String> {
    let devices = parse_ssh_devices(config).map_err(|error| error.to_string())?;
    if devices.iter().any(|device| device.id.as_str() == draft.name) {
        return Err(format!("ssh device {} already exists", draft.name));
    }
    let env_version = devices.first().map_or(ENV_VERSION, |device| &device.env_version);
    let key = Path::new(&draft.key_path);
    let key = key
        .strip_prefix("~")
        .map_or_else(|_| key.to_path_buf(), |rest| home.join(rest));
    let key = key.to_str().ok_or("the key file path is not text")?;
    let mut device = Table::new();
    for (name, value) in [
        ("id", draft.name.as_str()),
        ("user", &draft.user),
        ("address", &draft.address),
        ("key", key),
        ("root", &draft.work_folder),
        ("env_version", env_version),
    ] {
        device.insert(name.into(), value.into());
    }
    device.insert("projects".into(), Value::Array(Vec::new()));
    let list = Value::Array(vec![Value::Table(device)]);
    let added = toml::to_string(&Table::from_iter([("ssh_device".to_string(), list)]))
        .map_err(|_| "the device cannot be written as TOML")?;
    let gap = match config {
        "" => "",
        text if text.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    let text = format!("{config}{gap}{added}");
    parse_ssh_devices(&text).map_err(|error| error.to_string())?;
    Ok(text)
}

/// Appends the drafted device to the config file, which is created when absent; a refusal leaves it as it was.
pub fn write_device(file: &Path, draft: &DeviceDraft, home: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("the local config: {error}");
    let config = match std::fs::read_to_string(file) {
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        text => text.map_err(failed)?,
    };
    let text = with_device(&config, draft, home)?;
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    std::fs::write(file, text).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn draft(name: &str) -> DeviceDraft {
        DeviceDraft {
            name: name.into(),
            address: "host.example".into(),
            user: "builder".into(),
            key_path: "~/test-key".into(),
            work_folder: "/work".into(),
        }
    }

    #[test]
    fn the_file_is_created_then_appended_to() -> Outcome {
        let dir = TestDir::new("kapel-windowdevice", "append")?;
        let file = dir.join("kapel/config.toml");
        write_device(&file, &draft("dev-a"), &dir)?;
        let first = std::fs::read_to_string(&file)?;
        let first = format!(
            "# kept\n{}",
            first.replace("env_version = \"1\"", "env_version = \"7\"")
        );
        std::fs::write(&file, &first)?;
        write_device(&file, &draft("dev-b"), &dir)?;
        let text = std::fs::read_to_string(&file)?;
        assert!(text.starts_with(&first), "{text}");
        let devices = parse_ssh_devices(&text)?;
        let ids: Vec<&str> = devices.iter().map(|device| device.id.as_str()).collect();
        assert_eq!(ids, ["dev-a", "dev-b"]);
        let added = &devices[1];
        assert_eq!((added.root.as_str(), added.env_version.as_str()), ("/work", "7"));
        assert!(added.projects.is_empty());
        let key = dir.join("test-key");
        let target = kapel_device::SshTarget::new("builder", "host.example", key, None);
        assert_eq!(Ok(&added.target), target.as_ref());
        Ok(())
    }

    #[test]
    fn a_refusal_keeps_the_file_and_names_no_secret() -> Outcome {
        let dir = TestDir::new("kapel-windowdevice", "refused")?;
        let file = dir.join("config.toml");
        write_device(&file, &draft("dev-a"), &dir)?;
        let before = std::fs::read_to_string(&file)?;
        let mut relative = draft("dev-b");
        relative.key_path = "test-key".into();
        let mut spaced = draft("dev-b");
        spaced.address = "host.example x".into();
        let mut option = draft("dev-b");
        option.user = "-builder".into();
        for bad in [draft("dev-a"), relative, spaced, option] {
            let error = write_device(&file, &bad, &dir).err().ok_or("accepted")?;
            for secret in ["builder", "host.example", "test-key"] {
                assert!(!error.contains(secret), "{error}");
            }
            assert_eq!(std::fs::read_to_string(&file)?, before);
        }
        Ok(())
    }
}
