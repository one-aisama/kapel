//! Device card (R-061) and `parse_devices` for the text of devices.toml.

use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};

/// A device id that is never empty or only spaces; the field is private so it cannot be bypassed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct DeviceId(String);

impl DeviceId {
    pub fn new(id: impl Into<String>) -> Result<DeviceId, CardError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(CardError::EmptyId);
        }
        Ok(DeviceId(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for DeviceId {
    type Error = CardError;

    fn try_from(id: String) -> Result<Self, CardError> {
        DeviceId::new(id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Linux,
    Windows,
    Macos,
}

impl Os {
    /// Every system, in declaration order, so callers do not list the variants by hand.
    pub const ALL: [Os; 3] = [Os::Linux, Os::Windows, Os::Macos];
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

/// The programs a device needs to run sessions (R-057, R-061): on Linux, what the Bash sandbox uses.
/// The names are command names, the keys of a card's `programs`, because the probe runs the command;
/// `bwrap` is the command of bubblewrap.
pub fn session_programs(os: Os) -> &'static [&'static str] {
    match os {
        Os::Linux => &["bwrap", "socat"],
        Os::Windows | Os::Macos => &[],
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CardError {
    Syntax(String),
    EmptyId,
    DuplicateId(String),
    ZeroMemory(String),
    UnknownOs(String),
    UnknownKind(String),
    BadProgramVersion(String),
}

impl std::fmt::Display for CardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Deserialize)]
struct Probe {
    id: String,
    os: String,
    kind: String,
    memory_mib: u64,
    #[serde(default)]
    programs: BTreeMap<String, String>,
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
        let id = DeviceId::new(p.id)?.0;
        if !seen.insert(id.clone()) {
            return Err(CardError::DuplicateId(id));
        } else if p.memory_mib == 0 {
            return Err(CardError::ZeroMemory(id));
        } else if !matches!(p.os.as_str(), "linux" | "windows" | "macos") {
            return Err(CardError::UnknownOs(id));
        } else if !matches!(p.kind.as_str(), "own" | "cloud") {
            return Err(CardError::UnknownKind(id));
        }
        // A bare version such as 29.7.2: it must start with a digit, so a prefix like `v` is refused.
        let bare = |v: &String| v.starts_with(|c: char| c.is_ascii_digit());
        if let Some((name, _)) = p.programs.iter().find(|(_, v)| !bare(v)) {
            return Err(CardError::BadProgramVersion(name.clone()));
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
        assert_eq!(
            parse_devices(&card("dev-a", "beos", 1, "own")),
            Err(CardError::UnknownOs("dev-a".into()))
        );
        assert_eq!(
            parse_devices(&card("dev-a", "linux", 1, "x")),
            Err(CardError::UnknownKind("dev-a".into()))
        );
        assert_eq!(
            parse_devices(&card("dev-a", "linux", 0, "own")),
            Err(CardError::ZeroMemory("dev-a".into()))
        );
    }

    #[test]
    fn empty_or_prefixed_program_version_is_refused() {
        for bad in ["", "v26.8.1"] {
            let text = card("dev-a", "linux", 1, "own").replace("git = \"2.50\"", &format!("git = \"{bad}\""));
            assert_eq!(
                parse_devices(&text),
                Err(CardError::BadProgramVersion("git".into())),
                "{bad}"
            );
        }
    }

    #[test]
    fn macos_card_parses() {
        let cards = parse_devices(&card("dev-m", "macos", 4096, "own")).unwrap();
        assert_eq!((cards[0].os, cards[0].id.as_str()), (Os::Macos, "dev-m"));
    }

    #[test]
    fn all_lists_every_system_once() {
        for (i, os) in Os::ALL.into_iter().enumerate() {
            // No wildcard arm: a new variant does not compile until it is handled here.
            let (word, index) = match os {
                Os::Linux => ("linux", 0),
                Os::Windows => ("windows", 1),
                Os::Macos => ("macos", 2),
            };
            assert_eq!(i, index, "{word}");
            assert!(!Os::ALL[..i].contains(&os), "{word}");
            let cards = parse_devices(&card("dev-a", word, 1, "own")).unwrap();
            assert_eq!(cards[0].os, os);
        }
    }

    #[test]
    fn id_of_spaces_is_refused() {
        assert_eq!(DeviceId::new("   "), Err(CardError::EmptyId));
        assert_eq!(DeviceId::new("dev-a").unwrap().as_str(), "dev-a");
        assert_eq!(parse_devices(&card("  ", "linux", 1, "own")), Err(CardError::EmptyId));
        assert!(toml::from_str::<File<DeviceCard>>(&card("  ", "linux", 1, "own")).is_err());
        assert!(toml::from_str::<File<DeviceCard>>(&card("", "linux", 1, "own")).is_err());
    }
}
