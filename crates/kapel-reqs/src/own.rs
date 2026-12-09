//! The program's own requirement text by id, from its embedded requirements file.

use crate::doc::{self, Heading};

/// The full block text of `kapel:R-NNN` (or bare `R-NNN`) in the embedded requirements file.
pub fn own_requirement(id: &str) -> Option<String> {
    let id = id.trim();
    let id = id.strip_prefix("kapel:").unwrap_or(id);
    let number: u16 = id.strip_prefix("R-")?.parse().ok()?;
    doc::parse(include_str!("../../../docs/requirements.md"))
        .into_iter()
        .find(|block| matches!(block.heading, Heading::Requirement { number: n, .. } if n == number))
        .map(|block| block.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixed_id_gives_the_block() {
        let text = own_requirement("kapel:R-114").expect("R-114 exists");
        assert!(text.starts_with("### R-114 "));
        assert!(text.contains("- What:"));
    }

    #[test]
    fn bare_id_gives_the_same_block() {
        assert_eq!(own_requirement("R-114"), own_requirement("kapel:R-114"));
        assert!(own_requirement("R-114").is_some());
    }

    #[test]
    fn unknown_and_blank_ids_give_none() {
        assert_eq!(own_requirement("kapel:R-999999"), None);
        assert_eq!(own_requirement("  "), None);
    }
}
