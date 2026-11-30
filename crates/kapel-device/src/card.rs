//! Device card (R-061) and `parse_devices` for the text of devices.toml.

use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DeviceId(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Linux,
    Windows,
    Macos,
}

/// R-073: a cloud device is an ordinary card marked cloud; nothing starts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Own,
    Cloud,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Processor {
    pub cores: u32,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DeviceCard {
    pub id: DeviceId,
    pub os: Os,
    pub os_version: String,
    pub memory_mib: u64,
    pub processor: Processor,
    pub programs: BTreeMap<String, String>,
    pub env_version: String,
    pub projects: Vec<String>,
    pub kind: Kind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CardError {
    Syntax(String),
    EmptyId,
    DuplicateId(String),
    ZeroMemory(String),
    UnknownOs(String),
    UnknownKind(String),
}

#[derive(Deserialize)]
struct Probe {
    id: String,
    os: String,
    kind: String,
    memory_mib: u64,
}

#[derive(Deserialize)]
struct File<T> {
    #[serde(default = "Vec::new")]
    device: Vec<T>,
}

fn syntax(e: toml::de::Error) -> CardError {
    CardError::Syntax(e.to_string())
}
pub fn parse_devices(toml_text: &str) -> Result<Vec<DeviceCard>, CardError> {
    let mut seen = HashSet::new();
    for p in toml::from_str::<File<Probe>>(toml_text).map_err(syntax)?.device {
        let id = p.id;
        if id.is_empty() {
            return Err(CardError::EmptyId);
        } else if !seen.insert(id.clone()) {
            return Err(CardError::DuplicateId(id));
        } else if p.memory_mib == 0 {
            return Err(CardError::ZeroMemory(id));
        } else if !matches!(p.os.as_str(), "linux" | "windows" | "macos") {
            return Err(CardError::UnknownOs(id));
        } else if !matches!(p.kind.as_str(), "own" | "cloud") {
            return Err(CardError::UnknownKind(id));
        }
    }
    Ok(toml::from_str::<File<DeviceCard>>(toml_text).map_err(syntax)?.device)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, os: &str, mem: u64, kind: &str) -> String {
        format!(
            "[[device]]\nid = \"{id}\"\nos = \"{os}\"\nos_version = \"1.0\"\nmemory_mib = {mem}\n\
             env_version = \"0.1\"\nprojects = [\"proj-a\"]\nkind = \"{kind}\"\n\
             [device.processor]\ncores = 8\nmodel = \"cpu-x\"\n[device.programs]\ngit = \"2.50\"\n"
        )
    }

    #[test]
    fn linux_and_windows_cards_have_all_fields() {
        let text = card("dev-a", "linux", 16384, "own") + &card("dev-b", "windows", 8192, "own");
        let cards = parse_devices(&text).unwrap();
        assert_eq!(cards.len(), 2);
        let c = &cards[0];
        assert_eq!((c.os, c.memory_mib, c.kind), (Os::Linux, 16384, Kind::Own));
        assert_eq!(c.os_version, "1.0");
        assert_eq!(
            c.processor,
            Processor {
                cores: 8,
                model: "cpu-x".into()
            }
        );
        assert_eq!(c.programs.get("git").map(String::as_str), Some("2.50"));
        assert_eq!((c.env_version.as_str(), c.projects.len()), ("0.1", 1));
        assert_eq!(cards[1].os, Os::Windows);
    }

    #[test]
    fn cloud_card_is_marked_cloud() {
        let cards = parse_devices(&card("dev-a", "linux", 1024, "cloud")).unwrap();
        assert_eq!(cards[0].kind, Kind::Cloud);
    }

    #[test]
    fn bad_cards_are_typed_errors() {
        let dup = card("dev-a", "linux", 1, "own") + &card("dev-a", "linux", 1, "own");
        assert_eq!(parse_devices(&dup), Err(CardError::DuplicateId("dev-a".into())));
        assert_eq!(parse_devices(&card("", "linux", 1, "own")), Err(CardError::EmptyId));
        assert!(matches!(
            parse_devices(&card("dev-a", "beos", 1, "own")),
            Err(CardError::UnknownOs { .. })
        ));
        assert!(matches!(
            parse_devices(&card("dev-a", "linux", 1, "x")),
            Err(CardError::UnknownKind { .. })
        ));
        assert_eq!(
            parse_devices(&card("dev-a", "linux", 0, "own")),
            Err(CardError::ZeroMemory("dev-a".into()))
        );
    }
}
