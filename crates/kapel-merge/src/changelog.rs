//! List of changes per version, grouped as in Keep a Changelog.

use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Added,
    Changed,
    Deprecated,
    Removed,
    Fixed,
    Security,
}

const ORDER: [(Group, &str); 6] = [
    (Group::Added, "Added"),
    (Group::Changed, "Changed"),
    (Group::Deprecated, "Deprecated"),
    (Group::Removed, "Removed"),
    (Group::Fixed, "Fixed"),
    (Group::Security, "Security"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub group: Group,
    pub line: String,
}

/// Markdown for one version: groups in the fixed order, empty groups left out.
pub fn render(version: &str, entries: &[Entry]) -> String {
    let mut out = format!("## [{version}]\n");
    for (group, name) in ORDER {
        let mut lines = entries.iter().filter(|e| e.group == group).peekable();
        if lines.peek().is_none() {
            continue;
        }
        let _ = write!(out, "\n### {name}\n");
        for e in lines {
            let _ = writeln!(out, "- {}", e.line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(group: Group, line: &str) -> Entry {
        Entry {
            group,
            line: line.to_string(),
        }
    }

    #[test]
    fn fix_and_feature_appear_under_their_groups() {
        let md = render(
            "1.3.0",
            &[entry(Group::Fixed, "Fix a crash"), entry(Group::Added, "New export")],
        );
        assert_eq!(
            md,
            "## [1.3.0]\n\n### Added\n- New export\n\n### Fixed\n- Fix a crash\n"
        );
        assert!(!md.contains("### Changed"));
    }

    #[test]
    fn groups_come_in_fixed_order_and_entries_keep_their_order() {
        let md = render(
            "2.0.0",
            &[
                entry(Group::Security, "s"),
                entry(Group::Removed, "r"),
                entry(Group::Deprecated, "d"),
                entry(Group::Changed, "c2"),
                entry(Group::Changed, "c1"),
                entry(Group::Added, "a"),
                entry(Group::Fixed, "f"),
            ],
        );
        let heads: Vec<&str> = md.lines().filter(|l| l.starts_with("### ")).collect();
        assert_eq!(
            heads,
            [
                "### Added",
                "### Changed",
                "### Deprecated",
                "### Removed",
                "### Fixed",
                "### Security"
            ]
        );
        assert!(md.find("- c2").unwrap_or(0) < md.find("- c1").unwrap_or(0));
    }
}
