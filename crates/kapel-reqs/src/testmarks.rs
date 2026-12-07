//! Requirement numbers named by a marker in the text of test source files (R-149).

/// Every (line number from 1, requirement number) named after `marker` on one line.
pub fn marked(source: &str, marker: &str) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    if marker.is_empty() {
        return found;
    }
    for (index, line) in source.lines().enumerate() {
        let Some(at) = line.find(marker) else {
            continue;
        };
        let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        for word in line[at + marker.len()..].split([',', ' ']) {
            let digits = word.strip_prefix("R-").unwrap_or("");
            if let Ok(req) = digits.parse::<u32>() {
                found.push((number, req));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::marked;

    #[test]
    fn two_numbers_on_one_line() {
        let found = marked("// covers: R-012, R-013", "covers:");
        assert_eq!(found, vec![(1, 12), (1, 13)]);
    }

    #[test]
    fn two_lines() {
        let source = "fn a() {}\n// covers: R-001\n// covers: R-002 R-003\n";
        let found = marked(source, "covers:");
        assert_eq!(found, vec![(2, 1), (3, 2), (3, 3)]);
    }

    #[test]
    fn number_before_marker_is_ignored() {
        let found = marked("R-005 // covers: R-006", "covers:");
        assert_eq!(found, vec![(1, 6)]);
    }

    #[test]
    fn no_marker_gives_nothing() {
        assert!(marked("// see R-007\nfn x() {}", "covers:").is_empty());
    }
}
