//! Parent requirements checked by a test that a unit adds no test naming (R-149 gate part).

use crate::doc::{Heading, parse};
use crate::testmarks::marked;

/// Parents whose Check field says test.
pub fn checked(document: &str, parents: &[u32]) -> Vec<u32> {
    let blocks = parse(document);
    let by_test = |parent: &u32| {
        blocks.iter().any(|block| {
            matches!(&block.heading, Heading::Requirement { number, .. } if u32::from(*number) == *parent)
                && block.check.as_deref().is_some_and(|check| check.starts_with("test"))
        })
    };
    parents.iter().copied().filter(by_test).collect()
}

/// Parents whose Check field says test and that no added text names with the marker.
pub fn lacking(document: &str, parents: &[u32], added: &[(String, String)], marker: &str) -> Vec<u32> {
    let named: Vec<u32> = added
        .iter()
        .flat_map(|(_, text)| marked(text, marker))
        .map(|(_, req)| req)
        .collect();
    let blocks = parse(document);
    parents
        .iter()
        .copied()
        .filter(|parent| {
            let by_test = blocks.iter().any(|block| {
                matches!(&block.heading, Heading::Requirement { number, .. } if u32::from(*number) == *parent)
                    && block.check.as_deref().is_some_and(|check| check.starts_with("test"))
            });
            by_test && !named.contains(parent)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{checked, lacking};

    const DOCUMENT: &str = "\
### R-001 First
- What: a thing
- Check: test: run it
- Source: notes
- Origin: derived

### R-002 Second
- What: another thing
- Check: inspection
- Source: notes
- Origin: derived
";

    fn added(text: &str) -> Vec<(String, String)> {
        vec![("tests/a.rs".to_owned(), text.to_owned())]
    }

    #[test]
    fn test_parent_without_mark_is_lacking() {
        let found = lacking(DOCUMENT, &[1], &added("fn a() {}"), "covers:");
        assert_eq!(found, vec![1]);
    }

    #[test]
    fn test_parent_with_mark_is_not_lacking() {
        let found = lacking(DOCUMENT, &[1], &added("// covers: R-001"), "covers:");
        assert!(found.is_empty());
    }

    #[test]
    fn parent_checked_otherwise_is_never_lacking() {
        assert!(lacking(DOCUMENT, &[2], &added("fn a() {}"), "covers:").is_empty());
    }

    #[test]
    fn checked_keeps_the_parents_checked_by_test() {
        assert_eq!(checked(DOCUMENT, &[1, 2, 3]), vec![1]);
    }

    #[test]
    fn no_parents_gives_nothing() {
        assert!(lacking(DOCUMENT, &[], &[], "covers:").is_empty());
    }
}
