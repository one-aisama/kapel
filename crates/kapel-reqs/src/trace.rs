//! Table of requirements to the test files that name them, and the share no test names (R-149).

use crate::doc::{self, Heading};
use crate::testmarks;

/// Requirement number to the test files naming it, and the requirements no test names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub rows: Vec<(u32, Vec<String>)>,
    pub untested: Vec<u32>,
}

/// Build the table for the requirements whose Check field is a test; `sources` are (path, text).
pub fn build(document: &str, sources: &[(String, String)], marker: &str) -> Table {
    let marks: Vec<(&String, Vec<u32>)> = sources
        .iter()
        .map(|(path, text)| {
            let numbers = testmarks::marked(text, marker);
            (path, numbers.into_iter().map(|(_, req)| req).collect())
        })
        .collect();
    let mut table = Table {
        rows: Vec::new(),
        untested: Vec::new(),
    };
    for block in doc::parse(document) {
        let Heading::Requirement { number, .. } = block.heading else {
            continue;
        };
        if !block.check.is_some_and(|check| check.starts_with("test")) {
            continue;
        }
        let number = u32::from(number);
        let paths: Vec<String> = marks
            .iter()
            .filter(|(_, found)| found.contains(&number))
            .map(|(path, _)| (*path).clone())
            .collect();
        if paths.is_empty() {
            table.untested.push(number);
        } else {
            table.rows.push((number, paths));
        }
    }
    table
}

impl Table {
    /// (requirements no test names, requirements checked by a test).
    pub fn share(&self) -> (usize, usize) {
        (self.untested.len(), self.untested.len() + self.rows.len())
    }
}

#[cfg(test)]
mod tests {
    use super::build;

    const DOC: &str = "### R-001 One\n- What: a\n- Check: test: a\n### R-002 Two\n- What: b\n- Check: test: b\n### R-003 Three\n- What: c\n- Check: test: c\n### R-004 Four\n- What: d\n- Check: review\n";

    #[test]
    fn two_of_three_named() {
        let sources = vec![
            ("a.rs".to_owned(), "// covers: R-001".to_owned()),
            ("b.rs".to_owned(), "// covers: R-001, R-002".to_owned()),
        ];
        let table = build(DOC, &sources, "covers:");
        assert_eq!(
            table.rows,
            vec![
                (1, vec!["a.rs".to_owned(), "b.rs".to_owned()]),
                (2, vec!["b.rs".to_owned()])
            ]
        );
        assert_eq!(table.untested, vec![3]);
        assert_eq!(table.share(), (1, 3));
    }
}
