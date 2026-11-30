//! The rules core must not be longer than the limit set for it, or the check is red (R-085).

/// Result of checking the length of the rules core against the limit of the setting (R-106).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreCheck {
    pub lines: usize,
    pub limit: usize,
}

impl CoreCheck {
    /// Red exactly when the core is longer than the limit.
    pub fn is_red(&self) -> bool {
        self.lines > self.limit
    }
}

/// Physical lines of all parts of the rules core, blank lines included.
pub fn core_lines(parts: &[&str]) -> usize {
    parts.iter().map(|part| part.lines().count()).sum()
}

/// Checks the whole core, all parts together, against the limit.
pub fn check_core(parts: &[&str], limit: usize) -> CoreCheck {
    CoreCheck {
        lines: core_lines(parts),
        limit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_lines_count() {
        assert_eq!(core_lines(&["a\n\n  \nb\n"]), 4);
    }

    #[test]
    fn crlf_counts_as_one_break() {
        assert_eq!(core_lines(&["a\r\n\r\nb\r\n"]), 3);
    }

    #[test]
    fn final_newline_adds_no_line() {
        assert_eq!(core_lines(&["a\nb"]), 2);
        assert_eq!(core_lines(&["a\nb\n"]), 2);
    }

    #[test]
    fn empty_part_and_no_parts_have_no_lines() {
        assert_eq!(core_lines(&[""]), 0);
        assert_eq!(core_lines(&[]), 0);
        assert_eq!(core_lines(&["a", "", "b"]), 2);
    }

    #[test]
    fn equal_to_limit_is_green_and_one_above_is_red() {
        let at = check_core(&["a\nb\nc"], 3);
        assert_eq!(at, CoreCheck { lines: 3, limit: 3 });
        assert!(!at.is_red());
        assert!(check_core(&["a\nb\nc\nd"], 3).is_red());
    }

    #[test]
    fn parts_are_limited_together() {
        let parts = ["a\nb\n", "c\nd\n"];
        for part in parts {
            assert!(!check_core(&[part], 3).is_red());
        }
        assert!(check_core(&parts, 3).is_red());
    }

    #[test]
    fn larger_limit_turns_the_same_core_green() {
        let parts = ["a\nb\nc"];
        assert!(check_core(&parts, 2).is_red());
        assert!(!check_core(&parts, 5).is_red());
    }
}
