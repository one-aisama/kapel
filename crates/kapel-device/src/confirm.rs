//! Confirming a device card against what the device itself reported, with the Claude version pin (R-062).

use crate::card::DeviceCard;
use crate::probe::Probed;

/// The pinned Claude Code version; the value comes from settings and is passed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudePin(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mismatch {
    OsDiffers,
    MemoryOverstated,
    CoresOverstated,
    ProgramMissing(String),
    ClaudeMissing,
    ClaudeVersionNotPinned,
}

impl Mismatch {
    /// Short stable snake_case reason for the journal record.
    pub fn journal_reason(&self) -> String {
        match self {
            Mismatch::OsDiffers => "os_differs".into(),
            Mismatch::MemoryOverstated => "memory_overstated".into(),
            Mismatch::CoresOverstated => "cores_overstated".into(),
            Mismatch::ProgramMissing(n) => format!("program_missing_{}", slug(n)),
            Mismatch::ClaudeMissing => "claude_missing".into(),
            Mismatch::ClaudeVersionNotPinned => "claude_version_not_pinned".into(),
        }
    }

    pub fn message(&self) -> String {
        match self {
            Mismatch::OsDiffers => "the device runs another operating system than the card says".into(),
            Mismatch::MemoryOverstated => "the card states more memory than the device has".into(),
            Mismatch::CoresOverstated => "the card states more cores than the device has".into(),
            Mismatch::ProgramMissing(n) => format!("program {n} is not on the device"),
            Mismatch::ClaudeMissing => "Claude Code is not on the device".into(),
            Mismatch::ClaudeVersionNotPinned => "Claude Code is not the pinned version".into(),
        }
    }
}

fn slug(name: &str) -> String {
    name.to_ascii_lowercase()
        .replace(|c: char| !c.is_ascii_alphanumeric(), "_")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Confirmed,
    Rejected(Vec<Mismatch>),
}

/// The claude line prints text like `2.1.332 (Claude Code)`; the version is any word of it.
fn has_version(printed: &str, want: &str) -> bool {
    printed.split_whitespace().any(|w| w == want)
}

/// Collects every mismatch; a card below the probed memory or cores is fine (the card may reserve).
pub fn confirm(card: &DeviceCard, probed: &Probed, pin: &ClaudePin) -> Verdict {
    let mut found = Vec::new();
    if card.os != probed.os {
        found.push(Mismatch::OsDiffers);
    }
    if card.memory_mib > probed.memory_mib {
        found.push(Mismatch::MemoryOverstated);
    }
    if card.processor.cores > probed.cores {
        found.push(Mismatch::CoresOverstated);
    }
    for name in card.programs.keys().filter(|n| n.as_str() != "claude") {
        if !probed.programs.contains_key(name) {
            found.push(Mismatch::ProgramMissing(name.clone()));
        }
    }
    match &probed.claude_version {
        None => found.push(Mismatch::ClaudeMissing),
        Some(v) if !has_version(v, &pin.0) => found.push(Mismatch::ClaudeVersionNotPinned),
        Some(_) => {}
    }
    if found.is_empty() {
        Verdict::Confirmed
    } else {
        Verdict::Rejected(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::parse_devices;
    use crate::probe::parse_probe;

    const CARD: &str = "[[device]]\nid = \"dev-a\"\nos = \"linux\"\nos_version = \"6.1\"\nmemory_mib = 16384\nenv_version = \"0.1\"\nprojects = []\nkind = \"own\"\n[device.processor]\ncores = 8\nmodel = \"cpu-x\"\n[device.programs]\ngit = \"2.50\"\n";
    const PROBE: &str = "os=linux\nos_version=6.1\nmemory_mib=16384\ncores=8\ncpu_model=cpu-x\nprogram:git=git version 2.50\nclaude_version=2.1\n";

    fn run_pin(card: &str, probe: &str, pin: &str) -> Verdict {
        let cards = parse_devices(card).unwrap();
        confirm(&cards[0], &parse_probe(probe).unwrap(), &ClaudePin(pin.into()))
    }

    fn run(card: &str, probe: &str) -> Verdict {
        run_pin(card, probe, "2.1")
    }

    #[test]
    fn exact_card_is_confirmed_and_smaller_memory_too() {
        assert_eq!(run(CARD, PROBE), Verdict::Confirmed);
        assert_eq!(run(&CARD.replace("16384", "8192"), PROBE), Verdict::Confirmed);
    }

    #[test]
    fn overstated_memory_is_rejected() {
        let card = CARD.replace("16384", "32768");
        assert_eq!(run(&card, PROBE), Verdict::Rejected(vec![Mismatch::MemoryOverstated]));
    }

    #[test]
    fn less_memory_and_fewer_cores_is_confirmed() {
        let card = CARD.replace("16384", "4096").replace("cores = 8", "cores = 2");
        assert_eq!(run(&card, PROBE), Verdict::Confirmed);
    }

    #[test]
    fn claude_in_programs_is_not_probed_as_program() {
        let card = CARD.replace("git = \"2.50\"", "git = \"2.50\"\nclaude = \"2.1\"");
        assert_eq!(run(&card, PROBE), Verdict::Confirmed);
    }

    #[test]
    fn real_claude_version_line_matches_bare_pin() {
        let real = PROBE.replace("claude_version=2.1", "claude_version=2.1.332 (Claude Code)");
        assert_eq!(run_pin(CARD, &real, "2.1.332"), Verdict::Confirmed);
        let old = run_pin(CARD, &real, "2.1.330");
        assert_eq!(old, Verdict::Rejected(vec![Mismatch::ClaudeVersionNotPinned]));
    }

    #[test]
    fn os_cores_and_missing_program_are_found_in_order() {
        let card = CARD
            .replace("\"linux\"", "\"macos\"")
            .replace("cores = 8", "cores = 16")
            .replace("git = \"2.50\"", "git = \"2.50\"\nhg = \"1\"");
        let want = vec![
            Mismatch::OsDiffers,
            Mismatch::CoresOverstated,
            Mismatch::ProgramMissing("hg".into()),
        ];
        assert_eq!(run(&card, PROBE), Verdict::Rejected(want));
    }

    #[test]
    fn claude_problems_and_reasons() {
        let other = PROBE.replace("claude_version=2.1", "claude_version=2.2");
        assert_eq!(
            run(CARD, &other),
            Verdict::Rejected(vec![Mismatch::ClaudeVersionNotPinned])
        );
        let none = PROBE.replace("claude_version=2.1\n", "");
        assert_eq!(run(CARD, &none), Verdict::Rejected(vec![Mismatch::ClaudeMissing]));
        assert_eq!(
            Mismatch::ProgramMissing("g++".into()).journal_reason(),
            "program_missing_g__"
        );
        assert!(!Mismatch::OsDiffers.message().is_empty());
    }

    #[test]
    fn every_variant_has_a_reason() {
        let all = [
            (Mismatch::OsDiffers, "os_differs"),
            (Mismatch::MemoryOverstated, "memory_overstated"),
            (Mismatch::CoresOverstated, "cores_overstated"),
            (Mismatch::ProgramMissing("Git".into()), "program_missing_git"),
            (Mismatch::ClaudeMissing, "claude_missing"),
            (Mismatch::ClaudeVersionNotPinned, "claude_version_not_pinned"),
        ];
        for (m, reason) in all {
            assert_eq!(m.journal_reason(), reason);
            assert!(!m.message().is_empty());
        }
    }
}
