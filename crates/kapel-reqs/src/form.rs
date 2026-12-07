//! Check the form of a requirements document: headings, numbers, fields, origins and wording (R-025).

use std::fmt;

use crate::doc::{self, Block, Heading};
use crate::wording;

pub use crate::wording::HOW_DEFAULT;

/// One of the four fields every requirement must fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    What,
    /// The way to check the requirement.
    Check,
    Source,
    Origin,
}

/// The accepted beginnings of an `Origin` line.
const ORIGINS: [&str; 3] = ["owner's view", "owner's decision", "derived"];

/// One defect of form. `at` is the heading of the block that has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    MissingField {
        at: Heading,
        field: Field,
    },
    MalformedHeading {
        at: Heading,
    },
    /// The number is not greater than `after`: the previous well-formed one, or 0 for the first.
    NumberNotGrowing {
        at: Heading,
        after: u16,
    },
    UnknownOrigin {
        at: Heading,
    },
    /// The block has a deferred phrasing or a vague word.
    VagueWord {
        at: Heading,
        word: String,
    },
    /// A quoted span of What names code or a library.
    SaysHow {
        at: Heading,
        word: String,
    },
}

impl fmt::Display for Finding {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Self::MissingField { at, .. }
        | Self::MalformedHeading { at }
        | Self::NumberNotGrowing { at, .. }
        | Self::UnknownOrigin { at }
        | Self::VagueWord { at, .. }
        | Self::SaysHow { at, .. }) = self;
        match at {
            Heading::Requirement { number, .. } => write!(out, "R-{number:03}")?,
            Heading::Malformed(title) if title.is_empty() => out.write_str("(empty heading)")?,
            Heading::Malformed(title) => out.write_str(title)?,
        }
        match self {
            Self::MissingField { field, .. } => {
                write!(out, ": the '{field:?}' line is missing or empty")
            }
            Self::MalformedHeading { .. } => out.write_str(": the heading is not 'R-NNN name'"),
            Self::NumberNotGrowing { after, .. } => {
                write!(out, ": the number does not grow after R-{after:03}")
            }
            Self::UnknownOrigin { .. } => {
                let origins = ORIGINS.join("', '");
                write!(out, ": the origin does not start with one of '{origins}'")
            }
            Self::VagueWord { word, .. } => write!(out, ": vague word '{word}'"),
            Self::SaysHow { word, .. } => {
                write!(out, ": 'What' says how: '{word}' is quoted as code")
            }
        }
    }
}

/// The result of the form check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Blocks with a well-formed requirement heading.
    pub requirements: usize,
    /// Findings in document order.
    pub findings: Vec<Finding>,
}

impl Report {
    /// 0 only for at least one requirement and no finding, otherwise 1.
    pub fn exit_code(&self) -> u8 {
        u8::from(self.requirements == 0 || !self.findings.is_empty())
    }
}

/// One line per finding.
impl fmt::Display for Report {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.findings.iter().try_for_each(|finding| writeln!(out, "{finding}"))
    }
}

/// Check the form of every block of the document, with the default list of vague words.
pub fn check(document: &str) -> Report {
    check_with(document, wording::VAGUE)
}

/// As [`check`], with the caller's own list of vague words.
pub fn check_with(document: &str, vague: &[&str]) -> Report {
    check_with_lists(document, vague, wording::HOW_DEFAULT)
}

/// As [`check_with`], with the caller's own list of words that say how.
pub fn check_with_lists(document: &str, vague: &[&str], how: &[&str]) -> Report {
    let mut report = Report {
        requirements: 0,
        findings: Vec::new(),
    };
    let mut previous = 0;
    for block in doc::parse(document) {
        let at = block.heading.clone();
        let named = matches!(at, Heading::Requirement { .. });
        if let Heading::Requirement { number, .. } = block.heading {
            report.requirements += 1;
            let after = std::mem::replace(&mut previous, number);
            if number <= after {
                report.findings.push(Finding::NumberNotGrowing { at, after });
            }
        } else {
            report.findings.push(Finding::MalformedHeading { at });
        }
        check_fields(&block, &mut report.findings);
        check_origin(&block, &mut report.findings);
        if named {
            wording::check(&block, vague, how, &mut report.findings);
        }
    }
    report
}

fn check_fields(block: &Block, findings: &mut Vec<Finding>) {
    let fields = [
        (Field::What, &block.what),
        (Field::Check, &block.check),
        (Field::Source, &block.source),
        (Field::Origin, &block.origin),
    ];
    for (field, value) in fields {
        if value.is_none() {
            let at = block.heading.clone();
            findings.push(Finding::MissingField { at, field });
        }
    }
}

/// A missing origin is already a missing field.
fn check_origin(block: &Block, findings: &mut Vec<Finding>) {
    if let Some(origin) = &block.origin
        && !ORIGINS.iter().any(|known| origin.starts_with(known))
    {
        let at = block.heading.clone();
        findings.push(Finding::UnknownOrigin { at });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAN: &str = "\
### R-001 First
- What: a thing
- Check: test: run it
- Source: notes
- Origin: owner's view

### R-003 Second
- What: a thing
- Check: inspection
- Source: notes
- Origin: derived
";

    #[test]
    fn a_clean_document_gives_zero() {
        let report = check(CLEAN);
        assert_eq!((report.requirements, report.exit_code()), (2, 0));
        assert_eq!(report.to_string(), "");
    }

    #[test]
    fn an_empty_document_gives_one() {
        let report = check("");
        assert_eq!((report.requirements, report.exit_code()), (0, 1));
        assert!(report.findings.is_empty());
    }

    #[test]
    fn a_requirement_without_a_way_to_check_is_named_by_number() {
        let report = check(&CLEAN.replacen("- Check: inspection\n", "", 1));
        assert_eq!(report.exit_code(), 1);
        assert_eq!(report.to_string(), "R-003: the 'Check' line is missing or empty\n");
    }

    #[test]
    fn every_missing_or_empty_field_is_reported_in_document_order() {
        let report = check(
            "\
### R-002 First
- What:
- Check: test
- Origin: derived

### Loose heading
- Check: test
- Source: notes
- Origin: derived
",
        );
        assert_eq!((report.requirements, report.exit_code()), (1, 1));
        let expected = "\
R-002: the 'What' line is missing or empty
R-002: the 'Source' line is missing or empty
Loose heading: the heading is not 'R-NNN name'
Loose heading: the 'What' line is missing or empty
";
        assert_eq!(report.to_string(), expected);
    }

    #[test]
    fn every_kind_of_finding_is_reported_in_document_order() {
        let report = check(
            "\
### R-005 First
- What: a thing
- Check: test
- Source: notes
- Origin: owner's decision (frame 1)

### Loose heading
- What: a thing
- Check: test
- Source: notes
- Origin: guessed

### R-005 Repeat
- What: a thing
- Source: notes
- Origin: derived

### R-004 Lower
- What: a thing
- Check: test
- Source: notes
- Origin: the owner's view

### R-006 Grows again
- What: a thing
- Check: test
- Source: notes
- Origin: owner's view
",
        );
        assert_eq!((report.requirements, report.exit_code()), (4, 1));
        let expected = "\
Loose heading: the heading is not 'R-NNN name'
Loose heading: the origin does not start with one of 'owner's view', 'owner's decision', 'derived'
R-005: the number does not grow after R-005
R-005: the 'Check' line is missing or empty
R-004: the number does not grow after R-005
R-004: the origin does not start with one of 'owner's view', 'owner's decision', 'derived'
";
        assert_eq!(report.to_string(), expected);
    }

    #[test]
    fn a_first_heading_r_000_does_not_grow() {
        let report = check(&CLEAN.replacen("R-001", "R-000", 1));
        assert_eq!((report.requirements, report.exit_code()), (2, 1));
        assert_eq!(report.to_string(), "R-000: the number does not grow after R-000\n");
    }

    #[test]
    fn an_empty_heading_has_a_readable_name() {
        let report = check("### \n- What: a thing\n- Check: test\n- Source: notes\n- Origin: derived\n");
        assert_eq!(report.exit_code(), 1);
        assert_eq!(report.to_string(), "(empty heading): the heading is not 'R-NNN name'\n");
    }
}
