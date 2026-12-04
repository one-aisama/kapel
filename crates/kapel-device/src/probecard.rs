//! The device card built from what a probe of the device printed (R-061, R-073).

use crate::card::{DeviceCard, DeviceId, Kind, Processor, session_programs};
use crate::probe::Probed;

/// The version in a printed line, cut out the way `confirm` cuts it; "0" when no word holds one.
pub fn bare_version(printed: &str) -> String {
    printed
        .split_whitespace()
        .map(|w| {
            w.trim_start_matches(|c: char| !c.is_ascii_digit())
                .trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
        })
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
        .unwrap_or("0")
        .to_string()
}

/// The card of a probed device: the hardware and programs come from the probe, the rest from the caller.
pub fn card_from_probe(
    id: DeviceId,
    probed: &Probed,
    env_version: &str,
    projects: &[String],
    kind: Kind,
) -> DeviceCard {
    let claude = probed.claude_version.as_ref().map(|v| ("claude".to_string(), v));
    let programs = probed
        .programs
        .iter()
        .map(|(name, printed)| (name.clone(), printed))
        .chain(claude)
        .map(|(name, printed)| (name, bare_version(printed)))
        .collect();
    DeviceCard {
        id,
        os: probed.os,
        os_version: probed.os_version.clone(),
        memory_mib: probed.memory_mib,
        processor: Processor {
            cores: probed.cores,
            model: probed.cpu_model.clone(),
        },
        programs,
        env_version: env_version.to_string(),
        projects: projects.to_vec(),
        kind,
    }
}

/// The programs sessions need on this card's system that the card does not list.
pub fn missing_for_sessions(card: &DeviceCard) -> Vec<&'static str> {
    ["claude", "git"]
        .into_iter()
        .chain(session_programs(card.os).iter().copied())
        .filter(|name| !card.programs.contains_key(*name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::Os;
    use crate::confirm::{ClaudePin, Verdict, confirm};
    use crate::probe::parse_probe;

    const LINUX: &str = "os=linux\nos_version=6.1\nmemory_mib=16384\ncores=8\ncpu_model=cpu-x\n\
        program:bwrap=bubblewrap 0.9.0\nprogram:cargo=cargo 1.98.0 (abc 2000-01-01)\nprogram:git=git version 2.50\n\
        program:socat=socat version 1.8.0 on 01 Jan 2000 00:00:00\nclaude_version=2.1.332 (Claude Code)\n";
    const WINDOWS: &str = "os=windows\nos_version=10.0\nmemory_mib=8192\ncores=4\ncpu_model=cpu-y\n\
        program:git=git version 2.50.1.windows.1\nprogram:odd=no version here\n";

    fn card_of(probe: &str, kind: Kind) -> (DeviceCard, Probed) {
        let probed = parse_probe(probe).unwrap();
        let id = DeviceId::new("dev-a").unwrap();
        let card = card_from_probe(id, &probed, "0.1", &["proj-a".to_string()], kind);
        (card, probed)
    }

    fn versions(card: &DeviceCard) -> Vec<(&str, &str)> {
        card.programs.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect()
    }

    #[test]
    fn linux_card_has_all_fields_and_is_confirmed() {
        let (card, probed) = card_of(LINUX, Kind::Own);
        assert_eq!((card.id.as_str(), card.os, card.kind), ("dev-a", Os::Linux, Kind::Own));
        assert_eq!((card.os_version.as_str(), card.memory_mib), ("6.1", 16384));
        assert_eq!((card.processor.cores, card.processor.model.as_str()), (8, "cpu-x"));
        assert_eq!(
            (card.env_version.as_str(), card.projects.as_slice()),
            ("0.1", &["proj-a".to_string()][..])
        );
        let want = [
            ("bwrap", "0.9.0"),
            ("cargo", "1.98.0"),
            ("claude", "2.1.332"),
            ("git", "2.50"),
            ("socat", "1.8.0"),
        ];
        assert_eq!(versions(&card), want);
        let pin = ClaudePin(card.programs["claude"].clone());
        assert_eq!(confirm(&card, &probed, &pin), Verdict::Confirmed);
        assert!(missing_for_sessions(&card).is_empty());
    }

    #[test]
    fn windows_card_without_claude_lists_it_as_missing() {
        let (card, _) = card_of(WINDOWS, Kind::Cloud);
        assert_eq!((card.os, card.kind), (Os::Windows, Kind::Cloud));
        assert_eq!(versions(&card), [("git", "2.50.1.windows.1"), ("odd", "0")]);
        assert_eq!(missing_for_sessions(&card), ["claude"]);
    }

    #[test]
    fn windows_card_is_confirmed_against_its_probe() {
        let probe = WINDOWS.replace(
            "program:odd=no version here\n",
            "claude_version=2.1.332 (Claude Code)\n",
        );
        let (card, probed) = card_of(&probe, Kind::Own);
        let pin = ClaudePin(card.programs["claude"].clone());
        assert_eq!(confirm(&card, &probed, &pin), Verdict::Confirmed);
        assert!(missing_for_sessions(&card).is_empty());
    }

    #[test]
    fn empty_linux_card_misses_every_session_program() {
        let (card, _) = card_of(
            "os=linux\nos_version=6.1\nmemory_mib=1\ncores=1\ncpu_model=cpu-x\n",
            Kind::Own,
        );
        assert_eq!(missing_for_sessions(&card), ["claude", "git", "bwrap", "socat"]);
    }
}
