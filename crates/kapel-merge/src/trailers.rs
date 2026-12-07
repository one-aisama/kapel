//! Trailer lines of a merge commit, as Conventional Commits 1.0.0 footers.

use crate::growth::Kind;

pub fn lines(unit: &str, item: &str, requirements: &[String], kind: Option<Kind>) -> String {
    let mut out = format!("Unit: {unit}\nItem: {item}\n");
    if !requirements.is_empty() {
        out.push_str(&format!("Requirements: {}\n", requirements.join(", ")));
    }
    if let Some(kind) = kind {
        let word = match kind {
            Kind::Fix => "fix",
            Kind::Feature => "feature",
            Kind::Breaking => "breaking",
        };
        out.push_str(&format!("Kind: {word}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_requirements_and_kind_are_named() {
        let reqs = vec!["R-151".to_string(), "R-159".to_string()];
        let text = lines("U-1", "P-066", &reqs, Some(Kind::Feature));
        assert_eq!(
            text,
            "Unit: U-1\nItem: P-066\nRequirements: R-151, R-159\nKind: feature\n"
        );
    }

    #[test]
    fn empty_parts_are_omitted() {
        assert_eq!(lines("U-1", "P-1", &[], None), "Unit: U-1\nItem: P-1\n");
    }

    #[test]
    fn every_kind_has_its_word() {
        assert!(lines("U", "P", &[], Some(Kind::Fix)).ends_with("Kind: fix\n"));
        assert!(lines("U", "P", &[], Some(Kind::Breaking)).ends_with("Kind: breaking\n"));
    }
}
