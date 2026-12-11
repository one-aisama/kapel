//! A device of the window form: checked over ssh, written into the local machine config and connected (R-061).

use crate::devjournal::card_data;
use crate::devlist::DeviceList;
use crate::remoteconnect::{STEP, record_probe};
use kapel_core::core::Core;
use kapel_device::{DeviceId, Kind, SshDevice, card_from_probe, parse_ssh_devices, probe_over_ssh};
use kapel_link::{DeviceCheck, DeviceDraft};
use kapel_wire::device::device_event;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use toml::{Table, Value};

/// The environment version of a first device: the one a new project starts with.
const ENV_VERSION: &str = "1";

/// `config` with the drafted device appended; no project is admitted to it.
/// A leading `~` of the key path is `home`. The errors never hold the user, the address or the key path.
pub fn with_device(config: &str, draft: &DeviceDraft, home: &Path) -> Result<String, String> {
    let devices = parse_ssh_devices(config).map_err(|error| error.to_string())?;
    // `local` is the id of the core's own machine.
    if draft.name == "local" || devices.iter().any(|device| device.id.as_str() == draft.name) {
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

/// `config` with the projects of the ssh device `device` set to `projects`; the rest of the text is kept.
/// An unknown device or a project name that is empty or holds a character beyond letters, digits, `-`, `_` and `.` is refused.
pub fn with_admission(config: &str, device: &str, projects: &[String]) -> Result<String, String> {
    let name_ok = |name: &String| {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !projects.iter().all(name_ok) {
        return Err("a project name is not valid".into());
    }
    let mut document: toml_edit::DocumentMut = config.parse().map_err(|_| "the local config is not TOML")?;
    let table = document
        .get_mut("ssh_device")
        .and_then(|item| item.as_array_of_tables_mut())
        .and_then(|tables| {
            tables
                .iter_mut()
                .find(|t| t.get("id").and_then(|id| id.as_str()) == Some(device))
        })
        .ok_or_else(|| format!("no ssh device {device}"))?;
    table["projects"] = toml_edit::value(projects.iter().collect::<toml_edit::Array>());
    let text = document.to_string();
    parse_ssh_devices(&text).map_err(|error| error.to_string())?;
    Ok(text)
}

/// Rewrites the config file with the projects admitted to `device`; a refusal leaves it as it was.
pub fn write_admission(file: &Path, device: &str, projects: &[String]) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("the local config: {error}");
    let config = std::fs::read_to_string(file).map_err(failed)?;
    let text = with_admission(&config, device, projects)?;
    std::fs::write(file, text).map_err(failed)
}

/// Where the devices of the window form go, and the ssh program that reaches them.
#[derive(Debug, Clone)]
pub struct WindowDevices {
    pub file: PathBuf,
    pub home: PathBuf,
    /// Another ssh program than the one the config names (tests).
    pub ssh: Option<String>,
}

impl WindowDevices {
    /// The local config `local_config_text` reads; `None` with no home.
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Option<Self> {
        let set = |name| env(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let home = set("HOME")?;
        let base = set("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let file = base.join("kapel/config.toml");
        Some(Self { file, home, ssh: None })
    }

    /// The drafted device as `config` describes it, reached by the ssh program of `self`.
    fn device(&self, config: &str, name: &str) -> Result<SshDevice, String> {
        let devices = parse_ssh_devices(config).map_err(|error| error.to_string())?;
        let mut device = devices
            .into_iter()
            .find(|device| device.id.as_str() == name)
            .ok_or_else(|| format!("no ssh device {name}"))?;
        if let Some(ssh) = &self.ssh {
            device.target = device.target.with_program(ssh);
        }
        Ok(device)
    }

    /// Probes the drafted device; nothing is written.
    pub fn check(&self, draft: &DeviceDraft) -> Result<DeviceCheck, String> {
        let device = self.device(&with_device("", draft, &self.home)?, &draft.name)?;
        let probed =
            probe_over_ssh(&device.target, STEP).map_err(|_| format!("the probe of device {} failed", draft.name))?;
        let card = card_from_probe(device.id, &probed, &device.env_version, &[], Kind::Own);
        Ok(DeviceCheck {
            os: card_data(&card)["os"].as_str().unwrap_or_default().to_string(),
            memory_mib: card.memory_mib,
            processor: card.processor.model,
            programs: card.programs.into_keys().collect(),
        })
    }

    /// Writes the drafted device into the config, then probes and journals it; answers the seq of its confirmation.
    pub fn connect(&self, core: &mut Core, draft: &DeviceDraft) -> Result<(u64, SshDevice), String> {
        write_device(&self.file, draft, &self.home)?;
        let config = std::fs::read_to_string(&self.file).map_err(|error| format!("the local config: {error}"))?;
        let device = self.device(&config, &draft.name)?;
        let (_, seq) = record_probe(core, &config, &device)?;
        Ok((seq, device))
    }

    /// Admits `projects` to `device`: the config, every list and a new `device_added` with the latest card data
    /// of the device, so the pool rebuilt from the journal admits them at once; answers the seq of that event.
    pub fn admit(
        &self,
        core: &mut Core,
        lists: &[DeviceList],
        device: &str,
        projects: &[String],
    ) -> Result<u64, String> {
        let id = DeviceId::new(device).map_err(|error| error.to_string())?;
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let latest = events.rfind(|e| e.device.as_deref() == Some(device) && e.kind == "device_added");
        let mut data = latest
            .and_then(|e| e.data.clone())
            .ok_or_else(|| format!("no card of device {device}"))?;
        data["projects"] = projects.into();
        write_admission(&self.file, device, projects)?;
        for list in lists {
            list.set_projects(device, projects.to_vec());
        }
        let recorded = core.record(device_event("device_added", &id, data));
        recorded.map(|r| r.event().seq).map_err(|error| error.to_string())
    }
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

    #[test]
    fn a_device_with_no_project_is_admitted_two_and_an_unknown_one_is_refused() -> Outcome {
        let dir = TestDir::new("kapel-windowdevice", "admit")?;
        let file = dir.join("config.toml");
        write_device(&file, &draft("dev-a"), &dir)?;
        write_device(&file, &draft("dev-b"), &dir)?;
        let before = std::fs::read_to_string(&file)?;
        let two = ["proj-a".to_string(), "proj_b".to_string()];
        write_admission(&file, "dev-b", &two)?;
        let devices = parse_ssh_devices(&std::fs::read_to_string(&file)?)?;
        assert!(devices[0].projects.is_empty());
        assert_eq!(devices[1].projects, two);
        std::fs::write(&file, &before)?;
        for (device, projects) in [("dev-c", &two[..]), ("dev-a", &["bad name".to_string()][..])] {
            assert!(write_admission(&file, device, projects).is_err());
            assert_eq!(std::fs::read_to_string(&file)?, before);
        }
        Ok(())
    }

    #[test]
    fn an_admission_is_journaled_so_the_rebuilt_card_admits_and_a_removal_ends_it() -> Outcome {
        use crate::devcard::cards_from_events;
        use kapel_device::{Os, Probed, fit::admits};

        let dir = TestDir::new("kapel-windowdevice", "journaled")?;
        let file = dir.join("config.toml");
        write_device(&file, &draft("dev-a"), &dir)?;
        let list = DeviceList::from(parse_ssh_devices(&std::fs::read_to_string(&file)?)?);
        let devices = WindowDevices {
            file: file.clone(),
            home: dir.to_path_buf(),
            ssh: None,
        };
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let probed = Probed {
            os: Os::Linux,
            os_version: "6.1".into(),
            memory_mib: 8192,
            cores: 4,
            cpu_model: "cpu-x".into(),
            programs: Default::default(),
            claude_version: None,
        };
        let device = list.find("dev-a").ok_or("no device")?;
        let card = card_from_probe(device.id, &probed, "1", &[], Kind::Own);
        core.record(device_event("device_added", &card.id, card_data(&card)))?;
        let one = ["proj-a".to_string()];
        let lists = [list.clone(), DeviceList::from(list.to_vec())];
        devices.admit(&mut core, &lists, "dev-a", &one)?;
        let admitted = |core: &Core, project| {
            let cards = cards_from_events(core.events_after(0), "");
            cards.iter().any(|card| admits(card, project))
        };
        assert!(admitted(&core, "proj-a") && !admitted(&core, "proj-b"));
        assert!(lists.iter().all(|l| l.find("dev-a").is_some_and(|d| d.projects == one)));
        let rechecked = list.find("dev-a").ok_or("no device")?;
        let card = card_from_probe(rechecked.id, &probed, "1", &rechecked.projects, Kind::Own);
        assert!(admits(&card, "proj-a"));
        devices.admit(&mut core, &lists, "dev-a", &[])?;
        assert!(!admitted(&core, "proj-a"));
        assert!(devices.admit(&mut core, &lists, "dev-b", &one).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_window_checks_and_connects_a_device_with_no_secret() -> Outcome {
        use crate::host::Host;
        use crate::pageslive::HostLive;
        use crate::remoteconnect::tests::{CLAUDE_LINE, Stand, all_kinds};
        use kapel_pages::live::Live;

        let (done, waited) = std::sync::mpsc::channel();
        let host = std::sync::Arc::new(Host::new()?);
        std::thread::spawn(move || {
            for (name, claude) in [("window", CLAUDE_LINE), ("windowbare", ":")] {
                let stand = Stand::new(name, claude);
                let mut core = stand.journal();
                let devices = WindowDevices {
                    file: stand.0.join("config.toml"),
                    home: stand.0.to_path_buf(),
                    ssh: stand.0.join("ssh").to_str().map(String::from),
                };
                let mut live = HostLive::new(host.clone());
                live.window = Some(devices);
                let checked = live.check_device(&draft("dev-a"));
                let untouched = all_kinds(&core).is_empty() && !stand.0.join("config.toml").exists();
                let connected = live.connect_device(&mut core, &draft("dev-a"));
                let journal = format!("{connected:?} {:?}", core.events_after(0));
                drop(done.send((checked, untouched, connected, all_kinds(&core), journal)));
            }
        });
        let limit = std::time::Duration::from_secs(120);
        let (checked, untouched, connected, kinds, journal) = waited.recv_timeout(limit)?;
        let checked = checked.map_err(|refusal| format!("{refusal:?}"))?;
        assert_eq!((checked.os.as_str(), checked.processor.as_str()), ("linux", "cpu-x"));
        assert!(untouched && connected.is_ok(), "{journal}");
        assert_eq!(kinds, ["device_added", "device_confirmed"]);
        let rejected = waited.recv_timeout(limit)?;
        assert!(rejected.2.is_err(), "{}", rejected.4);
        assert_eq!(rejected.3, ["device_added", "device_rejected"]);
        for secret in ["builder", "host.example", "test-key"] {
            assert!(!journal.contains(secret) && !rejected.4.contains(secret), "{secret}");
        }
        Ok(())
    }
}
