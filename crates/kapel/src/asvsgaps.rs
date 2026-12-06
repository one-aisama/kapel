//! Application security level and the security rules not yet linked to it.

use serde::Deserialize;

/// A security rule linked to a requirement of a level.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Link {
    pub rule: String,
    pub level: u8,
}

#[derive(Deserialize)]
struct File {
    links: Vec<Link>,
}

/// The level of a setting value: none gives `None`, 1 to 3 give the number.
pub fn level_of(value: &str) -> Option<u8> {
    match value {
        "1" => Some(1),
        "2" => Some(2),
        "3" => Some(3),
        _ => None,
    }
}

/// The shipped links.
pub fn links() -> Result<Vec<Link>, String> {
    let text = include_str!("../../../templates/default-system/asvs-links.toml");
    toml::from_str::<File>(text)
        .map(|f| f.links)
        .map_err(|e| format!("asvs-links.toml: {e}"))
}

/// The security rules with no link at a level up to the chosen one.
pub fn gaps(level: u8, security_rules: &[String], links: &[Link]) -> Vec<String> {
    security_rules
        .iter()
        .filter(|r| !links.iter().any(|l| &l.rule == *r && l.level <= level))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Vec<String> {
        vec!["sec-a".to_string(), "sec-b".to_string()]
    }

    #[test]
    fn level_of_cases() {
        assert_eq!(level_of("none"), None);
        assert_eq!(level_of("1"), Some(1));
        assert_eq!(level_of("2"), Some(2));
        assert_eq!(level_of("3"), Some(3));
        assert_eq!(level_of("4"), None);
        assert_eq!(level_of(""), None);
    }

    #[test]
    fn data_file_parses_and_is_empty() {
        assert_eq!(links(), Ok(Vec::new()));
    }

    #[test]
    fn shipped_list_leaves_every_rule_a_gap() {
        let shipped = links().unwrap_or_default();
        assert_eq!(gaps(3, &rules(), &shipped), rules());
    }

    #[test]
    fn a_link_closes_the_rule_at_its_level_and_above() {
        let l = |level| {
            vec![Link {
                rule: "sec-a".to_string(),
                level,
            }]
        };
        for level in 1..=3 {
            assert_eq!(gaps(level, &rules(), &l(1)), vec!["sec-b".to_string()]);
        }
        assert_eq!(gaps(1, &rules(), &l(2)), rules());
        assert_eq!(gaps(2, &rules(), &l(2)), vec!["sec-b".to_string()]);
    }
}
