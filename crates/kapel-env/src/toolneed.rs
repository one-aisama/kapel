//! Tools a unit needs that a device card's programs do not list, and the install note.

use std::collections::BTreeMap;

/// The needed tool names the card does not list, sorted and unique.
pub fn tools_to_install(needed: &[String], programs: &BTreeMap<String, String>) -> Vec<String> {
    let mut missing: Vec<String> = needed
        .iter()
        .filter(|name| !programs.contains_key(*name))
        .cloned()
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

/// One line `install: a, b`, or None when nothing is to be installed.
pub fn install_note(tools: &[String]) -> Option<String> {
    if tools.is_empty() {
        None
    } else {
        Some(format!("install: {}", tools.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn card(list: &[&str]) -> BTreeMap<String, String> {
        list.iter().map(|s| (s.to_string(), "1.0".to_string())).collect()
    }

    #[test]
    fn lists_only_missing_sorted_unique() {
        let needed = names(&["zip", "git", "zip", "curl"]);
        let got = tools_to_install(&needed, &card(&["git"]));
        assert_eq!(got, names(&["curl", "zip"]));
    }

    #[test]
    fn nothing_missing_gives_empty() {
        let got = tools_to_install(&names(&["git"]), &card(&["git", "curl"]));
        assert!(got.is_empty());
    }

    #[test]
    fn note_joins_names() {
        assert_eq!(install_note(&names(&["a", "b"])), Some("install: a, b".to_string()));
    }

    #[test]
    fn note_is_none_for_empty() {
        assert_eq!(install_note(&[]), None);
    }
}
