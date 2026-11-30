//! Check the form of a requirements document: the four fields of each requirement (R-025).

use std::fmt;

use crate::doc::{self, Block, Heading};

/// One of the four fields every requirement must fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    What,
    /// The way to check the requirement.
    Check,
    Source,
    Origin,
}

/// One defect of form. `at` is the heading of the block that has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    MissingField { at: Heading, field: Field },
}

impl fmt::Display for Finding {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self::MissingField { at, field } = self;
        match at {
            Heading::Requirement { number, .. } => write!(out, "R-{number:03}")?,
            Heading::Malformed(title) => out.write_str(title)?,
        }
        write!(out, ": the '{field:?}' line is missing or empty")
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

/// Check the form of every block of the document.
pub fn check(document: &str) -> Report {
    let mut report = Report {
        requirements: 0,
        findings: Vec::new(),
    };
    for block in doc::parse(document) {
        if matches!(block.heading, Heading::Requirement { .. }) {
            report.requirements += 1;
        }
        check_fields(&block, &mut report.findings);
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
Loose heading: the 'What' line is missing or empty
";
        assert_eq!(report.to_string(), expected);
    }
}
