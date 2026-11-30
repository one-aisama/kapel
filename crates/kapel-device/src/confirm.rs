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
    ProgramVersionDiffers(String),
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
            Mismatch::ProgramVersionDiffers(n) => format!("program_version_differs_{}", slug(n)),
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
            Mismatch::ProgramVersionDiffers(n) => format!("program {n} has another version than the card says"),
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

/// A program prints text like `Docker version 29.7.2, build a7dcaa6fdb` or `jq-1.8.2`; the card version
/// is one word of it once the characters around the version (a leading `v` or `jq-`, a trailing comma) are removed.
fn program_has_version(printed: &str, want: &str) -> bool {
    printed.split_whitespace().any(|w| {
        w.trim_start_matches(|c: char| !c.is_ascii_digit())
            .trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
            == want
    })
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
    for (name, want) in card.programs.iter().filter(|(n, _)| n.as_str() != "claude") {
        match probed.programs.get(name) {
            None => found.push(Mismatch::ProgramMissing(name.clone())),
            Some(got) if !program_has_version(got, want) => {
                found.push(Mismatch::ProgramVersionDiffers(name.clone()));
            }
            Some(_) => {}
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
            (
                Mismatch::ProgramVersionDiffers("jq".into()),
                "program_version_differs_jq",
            ),
            (Mismatch::ClaudeMissing, "claude_missing"),
            (Mismatch::ClaudeVersionNotPinned, "claude_version_not_pinned"),
        ];
        for (m, reason) in all {
            assert_eq!(m.journal_reason(), reason);
            assert!(!m.message().is_empty());
        }
    }

    fn git_line(card_version: &str, printed: &str) -> Verdict {
        let card = CARD.replace("\"2.50\"", &format!("\"{card_version}\""));
        run(&card, &PROBE.replace("git version 2.50", printed))
    }

    #[test]
    fn card_version_matches_real_printed_lines() {
        let cases = [
            ("29.7.2", "Docker version 29.7.2, build a7dcaa6fdb"),
            ("26.8.1", "v26.8.1"),
            ("1.8.2", "jq-1.8.2"),
            ("2.50", "git version 2.50"),
        ];
        for (card_version, printed) in cases {
            assert_eq!(git_line(card_version, printed), Verdict::Confirmed, "{printed}");
        }
    }

    #[test]
    fn card_version_must_equal_the_whole_version() {
        let differs = Verdict::Rejected(vec![Mismatch::ProgramVersionDiffers("git".into())]);
        assert_eq!(git_line("2.5", "git version 2.50"), differs);
        assert_eq!(git_line("2.50", "git version 2.50.1"), differs);
        assert_eq!(git_line("7", "git version a7dcaa6fdb"), differs);
    }

    #[test]
    fn claude_pin_is_whole_word_equality() {
        let real = PROBE.replace("claude_version=2.1", "claude_version=2.1.332 (Claude Code)");
        let want = Verdict::Rejected(vec![Mismatch::ClaudeVersionNotPinned]);
        assert_eq!(run_pin(CARD, &real, "2.1.33"), want);
        assert_eq!(run_pin(CARD, &real, "2.1"), want);
    }
}
